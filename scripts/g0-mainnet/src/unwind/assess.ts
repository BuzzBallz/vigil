/**
 * Plain-words judgements on a composed unwind. No I/O.
 */

import { LAMPORTS_PER_SIGNATURE } from "../constants.ts";
import type { HealthPosition } from "./accounts.ts";
import { UnwindRefusal } from "./errors.ts";

/** Base fee (one signature) plus the priority fee, which is paid on the limit requested. */
export function networkFeeLamports(computeUnitLimit: number, microLamportsPerUnit: bigint): bigint {
  const priority = (BigInt(computeUnitLimit) * microLamportsPerUnit + 999_999n) / 1_000_000n;
  return LAMPORTS_PER_SIGNATURE + priority;
}

/**
 * How far below Vigil's own valuation the route sells, in basis points
 * (negative: above it). The reference is the position's value at `P_maint`
 * as `view_health` computes it (Phoenix's price, the mint's multiplier),
 * pro rata of the amount sold.
 */
export function discountToValuationBps(
  position: Pick<HealthPosition, "amount" | "value">,
  amount: bigint,
  quotedOut: bigint,
): bigint {
  if (position.amount === 0n || position.value === 0n) {
    return 10_000n;
  }
  const reference = (position.value * amount) / position.amount;
  if (reference === 0n) {
    return 10_000n;
  }
  return ((reference - quotedOut) * 10_000n) / reference;
}

/** Refuse a route that sells further below Vigil's valuation than `maxBps`. */
export function assertNotBelowValuation(discountBps: bigint, maxBps: number): void {
  if (discountBps > BigInt(maxBps)) {
    throw new UnwindRefusal(
      "PRICE_BELOW_VALUATION",
      `the route pays ${discountBps.toString()} bps less than Vigil's own valuation of the shares sold; the cap is ${maxBps} bps`,
    );
  }
}

const VIGIL_ERRORS: Readonly<Record<number, string>> = {
  6000: "an amount is zero",
  6021: "Phoenix paid out nothing: the hedge account has nothing to withdraw",
  6046: "a token account is not the owner's account for its mint",
  6044: "the position holds less than the amount asked",
  6089: "health after the transaction would be below the initial level (C_init + E < D): sell more, or repay more",
  6090: "Hawkeye returned no usable margin view of the hedge account",
  6091: "a corporate-action window blocks collateral withdrawal of this asset while debt is owed",
  6093: "the margin account owes nothing",
  6119: "begin_unwind was not a top-level instruction",
  6120: "begin_unwind found no later end_unwind for this margin account",
  6121: "begin_unwind refuses a transaction that carries a sweep",
  6123: "the hedge account holds a position or an order",
  6124: "the signer is not the margin account's owner",
};

/** `{"InstructionError":[index,{"Custom":code}]}` in plain words, with the instruction's label. */
export function explainFailure(err: unknown, labels: readonly string[]): string {
  const raw = JSON.stringify(err);
  if (typeof err !== "object" || err === null || !("InstructionError" in err)) {
    return `the transaction fails: ${raw}`;
  }
  const detail = err.InstructionError;
  if (!Array.isArray(detail) || typeof detail[0] !== "number") {
    return `the transaction fails: ${raw}`;
  }
  const index = detail[0];
  const label = labels[index] ?? `instruction ${index}`;
  const reason: unknown = detail[1];
  const custom =
    typeof reason === "object" && reason !== null && "Custom" in reason ? reason.Custom : undefined;
  if (typeof custom === "number") {
    const meaning = label.startsWith("vigil")
      ? (VIGIL_ERRORS[custom] ?? "see docs/contracts/program-interface.md, Errors")
      : label.startsWith("route")
        ? "the route's own error (a slippage or liquidity failure is the usual one) [I]"
        : "see that program's errors";
    return `instruction ${index} (${label}) fails with custom error ${custom}: ${meaning}`;
  }
  return `instruction ${index} (${label}) fails: ${JSON.stringify(reason)}`;
}
