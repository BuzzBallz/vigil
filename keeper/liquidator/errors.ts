/**
 * Error classes of the liquidator. Every class carries a `code` so that a log line can name the
 * failure without its message (`describeError` logs the name and the code, never the message: a
 * message can echo the RPC URL and the API key in it).
 */

/** Base class: a name of its own and the cause kept. */
export class LiquidatorError extends Error {
  readonly code: string;

  constructor(code: string, message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = new.target.name;
    this.code = code;
  }
}

/** One or more environment variables or arguments are missing or invalid. */
export class ConfigError extends LiquidatorError {
  readonly problems: readonly string[];

  constructor(problems: readonly string[]) {
    super("CONFIG", `invalid configuration:\n  - ${problems.join("\n  - ")}`);
    this.problems = problems;
  }
}

/** The key file could not be read or is not a 64-byte Solana keypair (its content is never echoed). */
export class KeyFileError extends LiquidatorError {}

/** An RPC call failed on every attempt of the backoff. */
export class RpcError extends LiquidatorError {}

/** A response that is not the documented shape. */
export class ResponseShapeError extends LiquidatorError {}

/** A sent transaction was not confirmed before its blockhash expired, or landed with an error. */
export class ConfirmationError extends LiquidatorError {}

/** A receipt could not be written (the file exists, or the directory is not writable). */
export class ReceiptError extends LiquidatorError {}

/** Why a transaction was not built: it does not fit, with or without the lookup table. */
export type CompositionRefusalCode = "TOO_LARGE" | "TOO_MANY_ACCOUNTS" | "REPAY_ZERO";

/**
 * The lookup table's part in a refusal: `none` configured, `refused` (configured but not usable),
 * `not_covering` (used, and the transaction still does not fit), `n/a` (no table involved).
 */
export type TableUse = "none" | "refused" | "not_covering" | "n/a";

export class CompositionRefusal extends LiquidatorError {
  readonly refusal: CompositionRefusalCode;
  readonly sizeBytes: number;
  readonly accountCount: number;
  readonly table: TableUse;

  constructor(
    refusal: CompositionRefusalCode,
    message: string,
    measured: { sizeBytes: number; accountCount: number },
    table: TableUse = "n/a",
  ) {
    super(refusal, message);
    this.refusal = refusal;
    this.sizeBytes = measured.sizeBytes;
    this.accountCount = measured.accountCount;
    this.table = table;
  }
}
