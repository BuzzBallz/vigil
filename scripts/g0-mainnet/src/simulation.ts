/**
 * What the simulation must show before anything is signed.
 *
 * 1. The transaction succeeds.
 * 2. The fee payer is debited rent(5,360 bytes) + fee, within a stated margin
 *    of 10,000 lamports, and never more than 0.04 SOL.
 * 3. No lamports move anywhere else, except the rent arriving on the trader
 *    account.
 * 4. No token account of the fee payer is part of the transaction, and no
 *    token program is invoked: only the System program and Phoenix run.
 * 5. The trader account that results is the one `link_phoenix` will accept.
 *
 * Everything here is a pure function of the RPC answers, so it is unit-tested.
 */

import type { Address } from "@solana/kit";

import { formatSol } from "./bytes.ts";
import {
  ABSOLUTE_MAX_DEBIT_LAMPORTS,
  COST_MARGIN_LAMPORTS,
  EXPECTED_FEE_LAMPORTS,
  PHOENIX_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
  TRADER_ACCOUNT_SPACE,
} from "./constants.ts";
import { AccountStateError, CostAssertionError, SimulationError } from "./errors.ts";
import type { RegistrationParties } from "./register-instructions.ts";
import type { AccountInfo, SimulationResult } from "./rpc.ts";
import { decodeTraderHeader } from "./trader-header.ts";
import type { TraderHeader } from "./trader-header.ts";
import { freshRegistrationProblems } from "./trader-state.ts";

export interface CostBounds {
  readonly rentLamports: bigint;
  readonly feeLamports: bigint;
  readonly marginLamports: bigint;
  /** `rent + fee`. */
  readonly minimumDebit: bigint;
  /** `rent + fee + margin`. */
  readonly maximumDebit: bigint;
}

/** The allowed range of the fee payer's debit for one registration. */
export function costBounds(rentLamports: bigint): CostBounds {
  const minimumDebit = rentLamports + EXPECTED_FEE_LAMPORTS;
  const maximumDebit = minimumDebit + COST_MARGIN_LAMPORTS;
  if (maximumDebit > ABSOLUTE_MAX_DEBIT_LAMPORTS) {
    throw new CostAssertionError(
      `the RPC reports a rent of ${formatSol(rentLamports)} SOL for ${TRADER_ACCOUNT_SPACE} bytes: ` +
        `with the fee that exceeds the hard ceiling of ${formatSol(ABSOLUTE_MAX_DEBIT_LAMPORTS)} SOL per registration`,
    );
  }
  return {
    rentLamports,
    feeLamports: EXPECTED_FEE_LAMPORTS,
    marginLamports: COST_MARGIN_LAMPORTS,
    minimumDebit,
    maximumDebit,
  };
}

/** Throw unless `debit` lies in `[rent + fee, rent + fee + margin]`. */
export function assertFeePayerDebit(debit: bigint, bounds: CostBounds): void {
  if (debit < bounds.minimumDebit || debit > bounds.maximumDebit) {
    throw new CostAssertionError(
      `the simulated transaction debits the fee payer ${formatSol(debit)} SOL (${debit.toString()} lamports), ` +
        `outside the allowed range [${bounds.minimumDebit.toString()}, ${bounds.maximumDebit.toString()}] lamports ` +
        `= rent ${bounds.rentLamports.toString()} + fee ${bounds.feeLamports.toString()}, margin ${bounds.marginLamports.toString()}`,
    );
  }
}

/** Is the fee payer able to pay for one registration? */
export type FeePayerFunding =
  | { readonly kind: "funded"; readonly lamports: bigint }
  | { readonly kind: "unfunded"; readonly lamports: bigint; readonly required: bigint };

/**
 * Classify the fee payer account. An account that exists but is not a plain
 * system wallet is an error, not "unfunded".
 */
export function classifyFeePayer(
  account: AccountInfo | null,
  feePayer: Address,
  bounds: CostBounds,
): FeePayerFunding {
  if (account === null) {
    return { kind: "unfunded", lamports: 0n, required: bounds.maximumDebit };
  }
  if (account.owner !== SYSTEM_PROGRAM_ID || account.data.length !== 0 || account.executable) {
    throw new AccountStateError(
      `the fee payer ${feePayer} is not a plain system wallet (owner ${account.owner}, ${account.data.length} bytes of data)`,
    );
  }
  return account.lamports >= bounds.maximumDebit
    ? { kind: "funded", lamports: account.lamports }
    : { kind: "unfunded", lamports: account.lamports, required: bounds.maximumDebit };
}

const INVOKE_LOG = /^Program ([1-9A-HJ-NP-Za-km-z]{32,44}) invoke \[\d+\]$/;

/** Every program the logs show being invoked, top level and by CPI. */
export function programsInvokedInLogs(logs: readonly string[]): string[] {
  const programs = new Set<string>();
  for (const line of logs) {
    const match = INVOKE_LOG.exec(line);
    if (match?.[1] !== undefined) {
      programs.add(match[1]);
    }
  }
  return [...programs];
}

const ALLOWED_PROGRAMS: readonly string[] = [PHOENIX_PROGRAM_ID, SYSTEM_PROGRAM_ID];

export interface SimulationInput {
  readonly simulation: SimulationResult;
  /** Accounts of the compiled message, in message order. */
  readonly staticAccounts: readonly Address[];
  readonly parties: RegistrationParties;
  /** Fee payer lamports read just before the simulation. */
  readonly feePayerLamportsBefore: bigint;
  readonly bounds: CostBounds;
  /** Every token account the fee payer owns (Token and Token-2022). */
  readonly feePayerTokenAccounts: readonly Address[];
}

export interface SimulationReport {
  readonly slot: number;
  readonly unitsConsumed: number | undefined;
  readonly feePayerLamportsBefore: bigint;
  readonly feePayerLamportsAfter: bigint;
  readonly feePayerDebit: bigint;
  /** The fee the node reports, when it reports one. */
  readonly reportedFee: bigint | undefined;
  /** Whether the debit comes from the simulation's own balances or from two account reads. */
  readonly balanceSource:
    "simulation pre/post balances" | "account read before + simulated account";
  /** Whether every account of the transaction could be checked for lamport movements. */
  readonly allBalancesChecked: boolean;
  readonly programsInvoked: readonly string[];
  readonly feePayerTokenAccountCount: number;
  readonly traderLamports: bigint;
  readonly traderDataLength: number;
  readonly traderHeader: TraderHeader;
}

/**
 * Check a simulation result against everything listed at the top of this
 * file. `simulation.accounts` must be the post-simulation state of
 * `[fee payer, trader account]`, in that order.
 */
export function evaluateSimulation(input: SimulationInput): SimulationReport {
  const { simulation, staticAccounts, parties, bounds } = input;

  if (simulation.err !== null) {
    throw new SimulationError(
      `the simulated transaction failed: ${JSON.stringify(simulation.err)}`,
      simulation.logs,
    );
  }
  if ((simulation.loadedAddressCount ?? 0) !== 0) {
    throw new SimulationError("the simulation loaded accounts from an address lookup table");
  }

  const [feePayerAfter, traderAfter] = simulation.accounts;
  if (feePayerAfter == null || traderAfter == null) {
    throw new SimulationError(
      "the simulation did not return the fee payer and the trader account",
      simulation.logs,
    );
  }

  // Lamports: the fee payer's debit, and nothing else moving.
  let feePayerBefore = input.feePayerLamportsBefore;
  let balanceSource: SimulationReport["balanceSource"] = "account read before + simulated account";
  let allBalancesChecked = false;
  const { preBalances, postBalances } = simulation;
  if (preBalances !== undefined && postBalances !== undefined) {
    if (
      preBalances.length !== staticAccounts.length ||
      postBalances.length !== staticAccounts.length
    ) {
      throw new SimulationError(
        `the simulation reports ${preBalances.length}/${postBalances.length} balances for ${staticAccounts.length} accounts`,
      );
    }
    staticAccounts.forEach((account, index) => {
      const before = preBalances[index] ?? 0n;
      const after = postBalances[index] ?? 0n;
      const delta = after - before;
      if (account === parties.feePayer) {
        feePayerBefore = before;
        if (after !== feePayerAfter.lamports) {
          throw new SimulationError(
            `fee payer balance is ${after.toString()} in postBalances but ${feePayerAfter.lamports.toString()} in the returned account`,
          );
        }
      } else if (account === parties.traderAccount) {
        if (before !== 0n || delta !== bounds.rentLamports) {
          throw new CostAssertionError(
            `the trader account goes from ${before.toString()} to ${after.toString()} lamports, expected 0 to the rent ${bounds.rentLamports.toString()}`,
          );
        }
      } else if (delta !== 0n) {
        throw new CostAssertionError(
          `the transaction moves ${delta.toString()} lamports on ${account}, which is neither the fee payer nor the trader account`,
        );
      }
    });
    balanceSource = "simulation pre/post balances";
    allBalancesChecked = true;
  }
  const feePayerDebit = feePayerBefore - feePayerAfter.lamports;
  assertFeePayerDebit(feePayerDebit, bounds);

  // The fee payer stays a plain system wallet.
  if (feePayerAfter.owner !== SYSTEM_PROGRAM_ID || feePayerAfter.data.length !== 0) {
    throw new SimulationError(
      `after the transaction the fee payer is owned by ${feePayerAfter.owner} with ${feePayerAfter.data.length} bytes of data`,
    );
  }

  // Tokens: none of the fee payer's token accounts is in the transaction, no
  // token balance is touched, and only Phoenix and the System program run.
  const touched = input.feePayerTokenAccounts.filter((account) => staticAccounts.includes(account));
  if (touched.length > 0) {
    throw new CostAssertionError(
      `the transaction names token accounts of the fee payer: ${touched.join(", ")}`,
    );
  }
  if ((simulation.tokenBalanceEntries ?? 0) !== 0) {
    throw new CostAssertionError(
      "the simulation reports token balances: a token account is involved",
    );
  }
  const invoked = new Set(programsInvokedInLogs(simulation.logs));
  for (const program of simulation.innerPrograms ?? []) {
    const resolved = typeof program === "number" ? staticAccounts[program] : program;
    if (resolved === undefined) {
      throw new SimulationError(
        `an inner instruction names account index ${program}, out of range`,
      );
    }
    invoked.add(resolved);
  }
  const programsInvoked = [...invoked];
  const foreign = programsInvoked.filter((program) => !ALLOWED_PROGRAMS.includes(program));
  if (foreign.length > 0) {
    throw new CostAssertionError(
      `the transaction invokes programs other than Phoenix and the System program: ${foreign.join(", ")}`,
    );
  }
  if (!invoked.has(PHOENIX_PROGRAM_ID)) {
    throw new SimulationError(
      "the simulation logs do not show Phoenix being invoked",
      simulation.logs,
    );
  }

  // The account that results.
  if (traderAfter.owner !== PHOENIX_PROGRAM_ID) {
    throw new SimulationError(`the resulting trader account is owned by ${traderAfter.owner}`);
  }
  if (traderAfter.data.length !== TRADER_ACCOUNT_SPACE) {
    throw new SimulationError(
      `the resulting trader account is ${traderAfter.data.length} bytes, expected ${TRADER_ACCOUNT_SPACE}`,
    );
  }
  if (traderAfter.lamports !== bounds.rentLamports) {
    throw new CostAssertionError(
      `the resulting trader account holds ${traderAfter.lamports.toString()} lamports, expected the rent ${bounds.rentLamports.toString()}`,
    );
  }
  const traderHeader = decodeTraderHeader(traderAfter.data);
  const problems = freshRegistrationProblems(traderHeader, {
    address: parties.traderAccount,
    authority: parties.authority,
  });
  if (problems.length > 0) {
    throw new SimulationError(
      `the simulated trader account is not the expected one: ${problems.join("; ")}`,
      simulation.logs,
    );
  }

  return {
    slot: simulation.slot,
    unitsConsumed: simulation.unitsConsumed,
    feePayerLamportsBefore: feePayerBefore,
    feePayerLamportsAfter: feePayerAfter.lamports,
    feePayerDebit,
    reportedFee: simulation.fee,
    balanceSource,
    allBalancesChecked,
    programsInvoked,
    feePayerTokenAccountCount: input.feePayerTokenAccounts.length,
    traderLamports: traderAfter.lamports,
    traderDataLength: traderAfter.data.length,
    traderHeader,
  };
}
