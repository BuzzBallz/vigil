/**
 * The liquidator's decisions, as pure functions of what a simulation answered. No network, no
 * clock, no key. Money is in integer atoms (bigint) everywhere: USDC atoms (6 decimals, the same
 * unit as the program's micro-USD), raw token units, lamports. The rounding direction of every
 * estimate is stated where it is made, and always goes against the liquidator.
 */

import type { Address } from "@solana/kit";

import { liquidatedEvents, liquidationCap, parseLogs } from "./events.ts";
import type { LiquidatedEvent, ParsedLogs } from "./events.ts";

/** Program error codes the decision reads (`docs/contracts/program-interface.md`, "Errors"). */
export const PROGRAM_CODES = {
  ZERO_AMOUNT: 6000,
  NOTHING_TO_REBALANCE: 6096,
  LIQUIDATION_OUTSIDE_OPEN: 6112,
  LIQUIDATION_PRICE_UNRELIABLE: 6113,
  LIQUIDATION_CORPORATE_ACTION: 6114,
  LIQUIDATION_ACCOUNT_HEALTHY: 6115,
  LIQUIDATION_ABOVE_CAP: 6117,
} as const;

const WAD = 10n ** 18n;
const BPS = 10_000n;
const MULTIPLIER_SCALE = 10n ** 12n;
const LAMPORTS_PER_SOL = 1_000_000_000n;
/** Solana's base fee per signature. */
export const LAMPORTS_PER_SIGNATURE = 5_000n;

const ceilDiv = (numerator: bigint, denominator: bigint): bigint =>
  (numerator + denominator - 1n) / denominator;

/** An account as a simulation left it (only the fields the decision reads). */
export interface AccountSnapshot {
  readonly lamports: bigint;
  readonly owner: Address;
  readonly data: Uint8Array;
}

/** Where a simulation failed: the instruction index and the custom code when there is one. */
export interface SimulationFailure {
  /** null: the transaction failed as a whole (fee payer, blockhash, size, ...). */
  readonly instructionIndex: number | null;
  /** The custom error code (`InstructionError: [i, { Custom: code }]`), null otherwise. */
  readonly code: number | null;
  /** `Custom`, the runtime's error name (`InvalidAccountData`, `AccountNotFound`, ...). */
  readonly kind: string;
}

export interface SimulationOutcome {
  /** null: the simulation succeeded. */
  readonly failure: SimulationFailure | null;
  readonly logs: readonly string[];
  readonly unitsConsumed: bigint | null;
  /** The watched accounts after the simulation, in the order they were asked; null when absent. */
  readonly accounts: readonly (AccountSnapshot | null)[];
}

/** The account's debt now, USDC atoms, rounded up (`Ledger::debt_of`). */
export function debtOf(debtShares: bigint, borrowIndex: bigint): bigint {
  return ceilDiv(debtShares * borrowIndex, WAD);
}

const U64_MAX = 2n ** 64n - 1n;

/**
 * The probe's repayment: twice the debt (at most `u64::MAX`, at least 1), as `tools/vigil-cli`'s
 * `liquidate --repay cap`. The cap never exceeds the debt, so `check_repay` refuses it and the
 * program logs the cap (6117).
 */
export function probeAmount(debt: bigint): bigint {
  const doubled = debt * 2n;
  if (doubled > U64_MAX) return U64_MAX;
  return doubled < 1n ? 1n : doubled;
}

/** What one `liquidate` simulation with twice the debt says about one position. */
export type ProbeVerdict =
  | { readonly kind: "healthy" }
  | {
      readonly kind: "wait";
      readonly reason: "OUTSIDE_OPEN" | "PRICE_UNRELIABLE" | "CORPORATE_ACTION";
    }
  /** Refused 6117: the cap is the number the program logged. */
  | { readonly kind: "capped"; readonly cap: bigint }
  /**
   * Refused 6000: the repayment buys less than one raw unit. `check_repay` tests the cap first,
   * so a probe above the cap does not meet it in practice; kept because the program answers it
   * on the same path (and logs the cap there too).
   */
  | { readonly kind: "dust"; readonly cap: bigint | null }
  | { readonly kind: "unknown"; readonly failure: SimulationFailure | null; readonly note: string };

/**
 * Read a probe. Only 6115, 6112, 6113, 6114, 6117 with its cap line and 6000, at `liquidate`'s
 * instruction index, are read; anything else is `unknown`, never `healthy`, and so is a probe the
 * program accepted (a repayment of twice the debt can never be within the cap).
 */
export function readProbe(
  outcome: SimulationOutcome,
  liquidateIndex: number,
  programId: Address,
): ProbeVerdict {
  if (outcome.failure === null) {
    return {
      kind: "unknown",
      failure: null,
      note: "liquidate accepted twice the debt: the cap rule says it cannot",
    };
  }
  const { failure } = outcome;
  if (failure.instructionIndex !== liquidateIndex) {
    return {
      kind: "unknown",
      failure,
      note: "the transaction failed outside liquidate (fee payer, account creation or runtime)",
    };
  }
  const parsed = parseLogs(outcome.logs);
  switch (failure.code) {
    case PROGRAM_CODES.LIQUIDATION_ACCOUNT_HEALTHY:
      return { kind: "healthy" };
    case PROGRAM_CODES.LIQUIDATION_OUTSIDE_OPEN:
      return { kind: "wait", reason: "OUTSIDE_OPEN" };
    case PROGRAM_CODES.LIQUIDATION_PRICE_UNRELIABLE:
      return { kind: "wait", reason: "PRICE_UNRELIABLE" };
    case PROGRAM_CODES.LIQUIDATION_CORPORATE_ACTION:
      return { kind: "wait", reason: "CORPORATE_ACTION" };
    case PROGRAM_CODES.LIQUIDATION_ABOVE_CAP: {
      const cap = liquidationCap(parsed, programId);
      return cap === null
        ? {
            kind: "unknown",
            failure,
            note: parsed.truncated
              ? "refused above the cap, the logs were truncated before the cap line"
              : "refused above the cap without the cap line",
          }
        : { kind: "capped", cap };
    }
    case PROGRAM_CODES.ZERO_AMOUNT:
      return { kind: "dust", cap: liquidationCap(parsed, programId) };
    case null:
    default:
      return {
        kind: "unknown",
        failure,
        note: "liquidate failed with an error the bot does not read",
      };
  }
}

/** What a `rebalance_hedge` simulation says. */
export type HedgeVerdict =
  | { readonly kind: "accepted" }
  | { readonly kind: "nothing_to_move" }
  | { readonly kind: "refused"; readonly failure: SimulationFailure };

export function readHedge(outcome: SimulationOutcome): HedgeVerdict {
  if (outcome.failure === null) {
    return { kind: "accepted" };
  }
  return outcome.failure.code === PROGRAM_CODES.NOTHING_TO_REBALANCE
    ? { kind: "nothing_to_move" }
    : { kind: "refused", failure: outcome.failure };
}

/** Why the bot does not liquidate an account it found liquidatable. */
export type RefusalCode =
  | "ZERO_BALANCE"
  | "CAP_ZERO"
  | "BELOW_ONE_RAW_UNIT"
  | "UNPROFITABLE"
  | "CAP_MOVED"
  | "NO_EVENT"
  | "EVENT_MISMATCH"
  | "STALE_PLAN"
  | "TOO_LARGE"
  | "TOO_MANY_ACCOUNTS"
  | "REPAY_ZERO";

export type RepayChoice =
  | {
      readonly kind: "repay";
      readonly amount: bigint;
      /** Which bound set the amount (the first in the order cap, balance, maximum on a tie). */
      readonly limitedBy: "cap" | "balance" | "max";
      /** The margin taken off the cap, bps: the configured one when the cap binds, 0 otherwise. */
      readonly capMarginBps: bigint;
    }
  | { readonly kind: "refused"; readonly reason: "ZERO_BALANCE" | "CAP_ZERO" };

/** The largest cap margin accepted, bps (10%). */
export const MAX_CAP_MARGIN_BPS = 1_000n;

/**
 * The cap less `marginBps`, rounded down, never below 1 atom (for a cap of at least 1). The cap is
 * computed from the live price and moves between the probe and the send by a few hundredths of a
 * percent [E, 7 Dec 2026]; a repayment of the exact cap is refused 6117 whenever it moved down.
 */
export function capLessMargin(cap: bigint, marginBps: bigint): bigint {
  if (cap <= 0n) return 0n;
  const less = (cap * (BPS - marginBps)) / BPS;
  return less < 1n ? 1n : less;
}

/**
 * `repay = min(cap less the margin, balance, maximum)`; refused when the balance or the cap is
 * zero. The margin (`capMarginBps`, 0 to `MAX_CAP_MARGIN_BPS`) applies only when the cap is the
 * bound that sets the amount: a balance or a maximum below the cap less the margin is repaid as it
 * is. The cap is compared after its margin, so a balance or maximum between the two is not repaid
 * whole (it would meet the same moving cap).
 */
export function chooseRepay(
  cap: bigint,
  balance: bigint,
  maxRepay: bigint | null,
  capMarginBps: bigint,
): RepayChoice {
  if (capMarginBps < 0n || capMarginBps > MAX_CAP_MARGIN_BPS) {
    throw new RangeError(
      `cap margin ${capMarginBps.toString()} bps: from 0 to ${MAX_CAP_MARGIN_BPS.toString()}`,
    );
  }
  if (balance <= 0n) {
    return { kind: "refused", reason: "ZERO_BALANCE" };
  }
  if (cap <= 0n) {
    return { kind: "refused", reason: "CAP_ZERO" };
  }
  let amount = capLessMargin(cap, capMarginBps);
  let limitedBy: "cap" | "balance" | "max" = "cap";
  if (balance < amount) {
    amount = balance;
    limitedBy = "balance";
  }
  if (maxRepay !== null && maxRepay < amount) {
    amount = maxRepay;
    limitedBy = "max";
  }
  return {
    kind: "repay",
    amount,
    limitedBy,
    capMarginBps: limitedBy === "cap" ? capMarginBps : 0n,
  };
}

export interface ExitCandidate {
  readonly slot: number;
  readonly mint: Address;
  /** What the bot can repay on this position: `min(cap, balance, maximum)`. */
  readonly executable: bigint;
}

/** The position with the largest executable repayment; a tie goes to the first slot. */
export function chooseExit<T extends ExitCandidate>(candidates: readonly T[]): T | null {
  let best: T | null = null;
  for (const candidate of candidates) {
    if (best === null || candidate.executable > best.executable) {
      best = candidate;
    }
  }
  return best;
}

/**
 * Value of `seized` raw units at the program's own valuation, micro-USD (= USDC atoms), rounded
 * down: `floor(seized · m · P_maint / (10^12 · 10^decimals))`, `valuation::token_value`.
 */
export function valueOfSeized(event: LiquidatedEvent, decimals: number): bigint {
  return (
    (event.seized * event.multiplier * event.priceMaint) /
    (MULTIPLIER_SCALE * 10n ** BigInt(decimals))
  );
}

/** `ceil(value · bps / 10,000)`: the cost of selling, rounded up. */
export function saleCost(value: bigint, bps: bigint): bigint {
  return ceilDiv(value * bps, BPS);
}

/** Base fee and priority fee of one transaction, lamports, the priority part rounded up. */
export function networkFeeLamports(
  signatures: number,
  computeUnitLimit: number,
  microLamportsPerUnit: bigint,
): bigint {
  return (
    BigInt(signatures) * LAMPORTS_PER_SIGNATURE +
    ceilDiv(microLamportsPerUnit * BigInt(computeUnitLimit), 1_000_000n)
  );
}

/** Lamports as USDC atoms at `solPriceAtoms` per SOL, rounded up. */
export function lamportsToUsdc(lamports: bigint, solPriceAtoms: bigint): bigint {
  return ceilDiv(lamports * solPriceAtoms, LAMPORTS_PER_SOL);
}

export interface ProfitEstimate {
  readonly valueOfSeized: bigint;
  readonly repay: bigint;
  readonly saleCost: bigint;
  readonly networkFee: bigint;
  /** `valueOfSeized − repay − saleCost − networkFee`, USDC atoms; may be negative. */
  readonly profit: bigint;
}

/** `profit = value_of_seized − repay − sale cost − network fee`, all USDC atoms. */
export function estimateProfit(input: {
  readonly event: LiquidatedEvent;
  readonly decimals: number;
  /** The exit's cost of turning the seizure into USDC (rounded up by the exit). */
  readonly saleCost: bigint;
  /** The network fee in USDC atoms (rounded up, `lamportsToUsdc`). */
  readonly networkFee: bigint;
}): ProfitEstimate {
  const value = valueOfSeized(input.event, input.decimals);
  return {
    valueOfSeized: value,
    repay: input.event.repay,
    saleCost: input.saleCost,
    networkFee: input.networkFee,
    profit: value - input.event.repay - input.saleCost - input.networkFee,
  };
}

/** What the exact simulation says about the planned repayment. */
export type ExactVerdict =
  | { readonly kind: "accepted"; readonly event: LiquidatedEvent }
  | {
      readonly kind: "refused";
      readonly reason: "BELOW_ONE_RAW_UNIT" | "CAP_MOVED" | "NO_EVENT" | "EVENT_MISMATCH";
      readonly cap: bigint | null;
    }
  | { readonly kind: "unknown"; readonly failure: SimulationFailure };

export function readExact(
  outcome: SimulationOutcome,
  liquidateIndex: number,
  expected: {
    readonly repay: bigint;
    readonly marginAccount: Address;
    readonly mint: Address;
    readonly liquidator: Address;
  },
  programId: Address,
): ExactVerdict {
  const parsed: ParsedLogs = parseLogs(outcome.logs);
  if (outcome.failure !== null) {
    const { failure } = outcome;
    if (failure.instructionIndex === liquidateIndex && failure.code === PROGRAM_CODES.ZERO_AMOUNT) {
      return {
        kind: "refused",
        reason: "BELOW_ONE_RAW_UNIT",
        cap: liquidationCap(parsed, programId),
      };
    }
    if (
      failure.instructionIndex === liquidateIndex &&
      failure.code === PROGRAM_CODES.LIQUIDATION_ABOVE_CAP
    ) {
      return { kind: "refused", reason: "CAP_MOVED", cap: liquidationCap(parsed, programId) };
    }
    return { kind: "unknown", failure };
  }
  const events = liquidatedEvents(parsed, programId);
  const [event] = events;
  if (event === undefined || events.length !== 1) {
    return { kind: "refused", reason: "NO_EVENT", cap: null };
  }
  if (
    event.repay !== expected.repay ||
    event.marginAccount !== expected.marginAccount ||
    event.mint !== expected.mint ||
    event.liquidator !== expected.liquidator
  ) {
    return { kind: "refused", reason: "EVENT_MISMATCH", cap: event.cap };
  }
  return { kind: "accepted", event };
}

/** `SetComputeUnitLimit` for `liquidate`: the interface document's recommended limit (1 / 4 / 8). */
export function liquidateUnits(positionCount: number): number {
  if (positionCount <= 1) return 700_000;
  return positionCount <= 4 ? 800_000 : 950_000;
}

/** `rebalance_hedge`: the shrink row (the largest) of the recommended limits (1 / 4 / 8). */
export function rebalanceUnits(positionCount: number): number {
  if (positionCount <= 1) return 750_000;
  return positionCount <= 4 ? 950_000 : 1_150_000;
}

/** The amount field of an SPL Token or Token-2022 account (offset 64, u64); null when too short. */
export function tokenAmount(snapshot: AccountSnapshot | null): bigint | null {
  if (snapshot === null || snapshot.data.length < 72) {
    return null;
  }
  return new DataView(
    snapshot.data.buffer,
    snapshot.data.byteOffset,
    snapshot.data.byteLength,
  ).getBigUint64(64, true);
}
