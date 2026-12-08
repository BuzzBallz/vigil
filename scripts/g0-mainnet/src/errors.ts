/**
 * Error classes of the `scripts/g0-mainnet` tooling.
 *
 * Every failure the scripts can report is one of these, so the command line
 * can tell an expected refusal (validation, cost, configuration) from a bug.
 */

/** Base class: sets `name` to the concrete class name. */
export class G0Error extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = new.target.name;
  }
}

/** Missing or invalid environment variable or command-line argument. */
export class ConfigError extends G0Error {}

/** `VIGIL_PROGRAM_ID` is not the `declare_id!` of the program source. */
export class ProgramIdMismatchError extends G0Error {}

/** The request never produced an HTTP response (DNS, TCP, TLS, timeout). Retryable. */
export class NetworkError extends G0Error {}

/** An HTTP response with a status outside 2xx. Retryable only for 429 and 5xx. */
export class HttpError extends G0Error {
  readonly status: number;
  /** First characters of the response body, for diagnosis. */
  readonly bodySnippet: string;
  /** Value of `Retry-After` in milliseconds, when the server sent one. */
  readonly retryAfterMs: number | undefined;

  constructor(
    message: string,
    details: { status: number; bodySnippet: string; retryAfterMs?: number | undefined },
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.status = details.status;
    this.bodySnippet = details.bodySnippet;
    this.retryAfterMs = details.retryAfterMs;
  }
}

/** A 2xx response whose body is not what the schema says. */
export class ResponseShapeError extends G0Error {}

/** A JSON-RPC error object returned by the Solana RPC. */
export class RpcError extends G0Error {
  readonly code: number;
  readonly data: unknown;

  constructor(message: string, details: { code: number; data: unknown }, options?: ErrorOptions) {
    super(message, options);
    this.code = details.code;
    this.data = details.data;
  }
}

/** The RPC endpoint is not Solana mainnet-beta. */
export class WrongClusterError extends G0Error {}

/** Why the allowlist refused a `build-register-ixs` response. */
export type RegisterValidationCode =
  | "FEE_PAYER_FIELD"
  | "TRADER_PDA_FIELD"
  | "MAX_POSITIONS_FIELD"
  | "INCLUDE_REGISTER_TRADER_FIELD"
  | "ONBOARDER_FIELD"
  | "INSTRUCTION_COUNT"
  | "PROGRAM_ID"
  | "FEE_PAYER_ROLE"
  | "ACCOUNT_COUNT"
  | "ACCOUNT_PUBKEY"
  | "ACCOUNT_SIGNER"
  | "ACCOUNT_WRITABLE"
  | "INSTRUCTION_DATA";

/** The `build-register-ixs` response is not exactly the two instructions we recognise. */
export class RegisterValidationError extends G0Error {
  readonly code: RegisterValidationCode;

  constructor(code: RegisterValidationCode, message: string) {
    super(`${code}: ${message}`);
    this.code = code;
  }
}

/** The compiled transaction is not the one that was validated. */
export class TransactionMismatchError extends G0Error {}

/** The simulation failed, or its result is not the expected state. */
export class SimulationError extends G0Error {
  readonly logs: readonly string[];

  constructor(message: string, logs: readonly string[] = [], options?: ErrorOptions) {
    super(message, options);
    this.logs = logs;
  }
}

/** The simulated cost or balance changes are outside what this step may spend. */
export class CostAssertionError extends G0Error {}

/** The keypair file is unreadable, malformed, or not the fee payer's. */
export class KeypairError extends G0Error {}

/** The transaction was not confirmed, or it failed on chain. */
export class ConfirmationError extends G0Error {}

/** A trader account on chain is not in the state this step expects. */
export class AccountStateError extends G0Error {}

/** The receipt could not be written. */
export class ReceiptError extends G0Error {}

/** A readable one-line description of anything thrown. */
export function describeError(error: unknown): string {
  if (error instanceof Error) {
    const cause = error.cause === undefined ? "" : ` (cause: ${describeError(error.cause)})`;
    return `${error.name}: ${error.message}${cause}`;
  }
  return `non-Error thrown: ${String(error)}`;
}
