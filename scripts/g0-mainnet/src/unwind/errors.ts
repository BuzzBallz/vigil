/** Error classes of the unwind and lookup-table commands. */

import { G0Error } from "../errors.ts";

/** Account data or return data that is not the layout this client knows. */
export class AccountDecodeError extends G0Error {}

/** The Vigil program is not deployed (or not executable) on the cluster read. */
export class ProgramNotDeployedError extends G0Error {}

/** The chain is not in a state an unwind can start from (no margin account, no debt, ...). */
export class UnwindStateError extends G0Error {}

/** The hedge account holds a position or a resting order: its cash cannot come out yet. */
export class HedgeNotFlatError extends G0Error {}

/** The hedge account holds no cash to withdraw. */
export class NothingToWithdrawError extends G0Error {}

/** Vigil's lookup table is missing, inactive, foreign or incomplete. */
export class LookupTableError extends G0Error {}

/** Why the composition refused to build the transaction. */
export type UnwindRefusalCode =
  | "NO_DEBT"
  | "AMOUNT_ZERO"
  | "POSITION_NOT_HELD"
  | "AMOUNT_ABOVE_POSITION"
  | "INPUT_MINT"
  | "OUTPUT_MINT"
  | "SWAP_MODE"
  | "AMOUNT_MISMATCH"
  | "ROUTE_PROGRAM"
  | "ROUTE_INSTRUCTION"
  | "ROUTE_TERMS"
  | "ROUTE_ACCOUNTS"
  | "ROUTE_SIGNER"
  | "FOREIGN_INSTRUCTION"
  | "SLIPPAGE_ABOVE_CAP"
  | "PRICE_IMPACT_ABOVE_CAP"
  | "PRICE_BELOW_VALUATION"
  | "REPAY_NOT_COVERED"
  | "FULL_EXIT_NOT_COVERED"
  | "LOOKUP_TABLE_INCOMPLETE"
  | "LOOKUP_TABLE_UNKNOWN"
  | "TOO_MANY_ACCOUNTS"
  | "TOO_LARGE"
  | "COMPUTE_LIMIT";

/** The composition refused: the transaction it would build is unsafe or would not fit. */
export class UnwindRefusal extends G0Error {
  readonly code: UnwindRefusalCode;

  constructor(code: UnwindRefusalCode, message: string) {
    super(`${code}: ${message}`);
    this.code = code;
  }
}

/** A quote-service answer that is not the documented shape, or that refuses the request. */
export class QuoteServiceError extends G0Error {}
