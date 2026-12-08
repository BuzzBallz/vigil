/**
 * The registration of the two trader accounts, trade authority first, then
 * hedge authority, strictly one after the other.
 *
 * For each account that does not exist yet:
 *
 *   build (Phoenix API) -> allowlist -> assemble -> re-check the compiled bytes
 *   -> simulate -> cost and state assertions -> summary
 *
 * and only with `send: true`:
 *
 *   -> load the key -> sign -> send (Phoenix API) -> confirm -> read the
 *   account back -> receipt.
 *
 * Any refusal stops the run before a signature exists. In send mode, a role
 * that does not end as expected stops the roles after it.
 *
 * Network, key and clock are injected, so the whole sequence is unit-tested
 * with fakes; the real ones are wired in `cli/register.ts`.
 */

import type { Address } from "@solana/kit";

import { formatSol } from "./bytes.ts";
import {
  EXPECTED_FEE_LAMPORTS,
  PHOENIX_ONBOARDER,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  TRADER_ACCOUNT_SPACE,
} from "./constants.ts";
import {
  AccountStateError,
  ConfirmationError,
  describeError,
  HttpError,
  NetworkError,
  RegisterValidationError,
} from "./errors.ts";
import type { FeePayerSigner } from "./keypair.ts";
import type { Logger } from "./logger.ts";
import { field, headerLines } from "./output.ts";
import type { Out } from "./output.ts";
import { addressesOfRole, ROLES } from "./pda.ts";
import type { DerivedAddresses, Role } from "./pda.ts";
import type { PhoenixApi, SendRegisterResponse } from "./phoenix-api.ts";
import { buildReceipt } from "./receipt.ts";
import type { Receipt } from "./receipt.ts";
import { validateBuildRegisterResponse } from "./register-instructions.ts";
import type { RegistrationParties } from "./register-instructions.ts";
import type { Sleep } from "./retry.ts";
import type { Commitment, ConfirmedTransaction, SignatureStatus, SolanaRpc } from "./rpc.ts";
import { classifyFeePayer, costBounds, evaluateSimulation } from "./simulation.ts";
import type { CostBounds, SimulationReport } from "./simulation.ts";
import { assembleRegisterTransaction, wireBase64 } from "./transaction.ts";
import type { AssembledTransaction } from "./transaction.ts";
import { freshRegistrationProblems, inspectTraderAccount } from "./trader-state.ts";
import type { TraderAccountState } from "./trader-state.ts";

export interface RegisterConfig {
  readonly derived: DerivedAddresses;
  readonly feePayer: Address;
  /** `false` is the dry run: nothing is signed, nothing is sent. */
  readonly send: boolean;
  readonly apiBaseUrl: string;
}

export interface RegisterDeps {
  readonly rpc: SolanaRpc;
  readonly api: PhoenixApi;
  readonly logger: Logger;
  readonly out: Out;
  /** Called at most once, only in send mode, right before the first signature. */
  readonly loadSigner: () => Promise<FeePayerSigner>;
  /** Writes the receipt and returns where. */
  readonly saveReceipt: (receipt: Receipt) => string;
  readonly sleep: Sleep;
  readonly now: () => Date;
}

export type RoleOutcome =
  /** The account already exists and is the one `link_phoenix` will accept: nothing to do. */
  | { readonly role: Role; readonly kind: "already-registered" }
  /** Something is at the address, but not what we need. A human must look. */
  | { readonly role: Role; readonly kind: "needs-attention"; readonly reason: string }
  /** Dry run: the transaction was validated; `simulated` is false when the payer is unfunded. */
  | { readonly role: Role; readonly kind: "validated"; readonly simulated: boolean }
  | {
      readonly role: Role;
      readonly kind: "registered";
      readonly signature: string;
      readonly slot: number;
      readonly receiptPath: string | null;
    }
  | { readonly role: Role; readonly kind: "failed"; readonly stage: Stage; readonly reason: string }
  | { readonly role: Role; readonly kind: "not-attempted"; readonly reason: string };

export type Stage =
  | "read-chain"
  | "build"
  | "validate"
  | "assemble"
  | "funding"
  | "simulate"
  | "sign"
  | "send"
  | "confirm"
  | "verify"
  | "receipt";

export interface RegisterOutcome {
  readonly roles: readonly RoleOutcome[];
  /** 0: everything ended as expected. 1: a refusal or a failure. 2: an existing account needs attention. */
  readonly exitCode: 0 | 1 | 2;
}

const POLL_INTERVAL_MS = 2000;
const CONFIRMATION_TIMEOUT_MS = 5 * 60 * 1000;
const FINALIZATION_WAIT_MS = 60 * 1000;
const TRANSACTION_FETCH_TIMEOUT_MS = 60 * 1000;

/** An error tagged with the stage it happened in. */
class StageFailure extends Error {
  readonly stage: Stage;

  constructor(stage: Stage, cause: unknown) {
    super(describeError(cause), { cause });
    this.name = "StageFailure";
    this.stage = stage;
  }
}

async function at<T>(stage: Stage, operation: () => Promise<T> | T): Promise<T> {
  try {
    return await operation();
  } catch (error: unknown) {
    throw error instanceof StageFailure ? error : new StageFailure(stage, error);
  }
}

function describeState(state: TraderAccountState): string {
  switch (state.kind) {
    case "absent":
      return "absent (not registered yet)";
    case "not-phoenix":
      return `occupied, but not owned by Phoenix: owner ${state.owner}, ${formatSol(state.lamports)} SOL, ${state.dataLength} bytes`;
    case "undecodable":
      return `owned by Phoenix but not a trader account: ${state.reason}`;
    case "registered":
      return state.problems.length === 0
        ? "registered and activated"
        : `registered, but not usable as is: ${state.problems.join("; ")}`;
  }
}

/** What an HTTP or network failure of `send-register-ixs` means for the check. */
function explainSendFailure(role: Role, error: unknown): string[] {
  const which =
    role === "trade"
      ? "the FIRST registration (trade authority): the question is whether Phoenix accepts an off-curve PDA authority"
      : "the SECOND registration (hedge authority): the question is whether Phoenix accepts a second authority paid by the same fee payer";
  const lines = [`This was ${which}.`];
  if (error instanceof HttpError) {
    lines.push(`Phoenix answered HTTP ${error.status}. Body: ${error.bodySnippet || "(empty)"}`);
    if (error.status === 429) {
      lines.push(
        "HTTP 429 is a rate limit, not a refusal of the authority. Wait and run the same command again (RUNBOOK.md: When something fails).",
      );
    } else if (error.status >= 500) {
      lines.push(
        "HTTP 5xx after five attempts is a server-side failure, not an answer to the gate. Run `status`, then retry later (RUNBOOK.md: When something fails).",
      );
    } else {
      lines.push(
        "HTTP 4xx is Phoenix refusing this transaction. Keep the body above: it is the answer to the gate (RUNBOOK.md: When something fails).",
      );
    }
  } else if (error instanceof NetworkError) {
    lines.push(
      "No response reached us after five attempts. The transaction was not seen on chain before its blockhash expired.",
    );
  }
  return lines;
}

interface SendResult {
  readonly signature: string;
  readonly status: SignatureStatus;
  readonly confirmationStatus: Commitment;
  readonly transaction: ConfirmedTransaction;
  readonly sendResponse: SendRegisterResponse | null;
}

export async function runRegister(
  config: RegisterConfig,
  deps: RegisterDeps,
): Promise<RegisterOutcome> {
  const { derived, feePayer, send } = config;
  const { rpc, api, logger, out, sleep } = deps;
  const outcomes: RoleOutcome[] = [];
  let signer: FeePayerSigner | undefined;

  out(send ? "MODE: SEND (real funds)" : "MODE: DRY RUN (nothing is signed, nothing is sent)");
  out(field("fee payer", feePayer));
  out(field("owner", derived.owner));
  out(field("Vigil program id", derived.programId));
  out(field("Phoenix API", config.apiBaseUrl));
  out("");

  // What one registration may cost, and whether the fee payer can pay for all of them.
  const rent = await rpc.getMinimumBalanceForRentExemption(TRADER_ACCOUNT_SPACE);
  const bounds = costBounds(rent);
  const feePayerTokenAccounts = [
    ...(await rpc.getTokenAccountsByOwner(feePayer, SPL_TOKEN_PROGRAM_ID)),
    ...(await rpc.getTokenAccountsByOwner(feePayer, SPL_TOKEN_2022_PROGRAM_ID)),
  ];
  const initial = await rpc.getMultipleAccounts(
    ROLES.map((role) => addressesOfRole(derived, role).trader.address),
    "confirmed",
  );
  const toRegister = ROLES.filter((_, index) => initial.accounts[index] === null).length;
  const feePayerAccount = (await rpc.getAccount(feePayer, "confirmed")).account;
  const feePayerLamports = feePayerAccount?.lamports ?? 0n;
  const neededForAll = bounds.maximumDebit * BigInt(toRegister);
  out(
    field("rent of one trader account", `${formatSol(rent)} SOL (${TRADER_ACCOUNT_SPACE} bytes)`),
  );
  out(field("fee of one transaction", `${formatSol(EXPECTED_FEE_LAMPORTS)} SOL (2 signatures)`));
  out(field("accounts still to register", toRegister.toString()));
  out(field("at most, for all of them", `${formatSol(neededForAll)} SOL`));
  out(field("fee payer balance", `${formatSol(feePayerLamports)} SOL`));
  out("");

  let halted: string | null = null;
  if (send && feePayerLamports < neededForAll) {
    halted = `the fee payer holds ${formatSol(feePayerLamports)} SOL, less than the ${formatSol(neededForAll)} SOL needed for ${toRegister} registration(s)`;
    out(`STOP: ${halted}. Nothing was signed.`);
    out("");
  }

  for (const role of ROLES) {
    const { authority, trader } = addressesOfRole(derived, role);
    const parties: RegistrationParties = {
      feePayer,
      authority: authority.address,
      traderAccount: trader.address,
    };
    out(`=== ${role} authority ===`);
    out(field("authority (PDA of our program)", authority.address));
    out(field("trader account (Phoenix PDA)", trader.address));

    if (halted !== null) {
      out(field("result", `NOT ATTEMPTED: ${halted}`));
      out("");
      outcomes.push({ role, kind: "not-attempted", reason: halted });
      continue;
    }

    try {
      const outcome = await registerOne(role, parties);
      outcomes.push(outcome);
      if (send && (outcome.kind === "needs-attention" || outcome.kind === "failed")) {
        halted = `the ${role} registration did not end as expected`;
      }
    } catch (error: unknown) {
      const stage = error instanceof StageFailure ? error.stage : "read-chain";
      const reason = error instanceof StageFailure ? error.message : describeError(error);
      logger.error({ role, stage, reason }, "registration step failed");
      out(field("result", `FAILED at stage "${stage}"`));
      out(`  ${reason}`);
      const cause = error instanceof StageFailure ? error.cause : error;
      if (stage === "send" || stage === "confirm") {
        for (const line of explainSendFailure(role, cause)) {
          out(`  ${line}`);
        }
      }
      if (
        cause instanceof Error &&
        "logs" in cause &&
        Array.isArray(cause.logs) &&
        cause.logs.length > 0
      ) {
        out("  simulation logs:");
        for (const line of cause.logs as readonly unknown[]) {
          out(`    ${String(line)}`);
        }
      }
      if (cause instanceof RegisterValidationError) {
        out("  The response of build-register-ixs is not the transaction this tool recognises.");
        out(
          "  Nothing was signed. Do not work around this check (RUNBOOK.md: When something fails).",
        );
      }
      outcomes.push({ role, kind: "failed", stage, reason });
      if (send) {
        halted = `the ${role} registration failed at stage "${stage}"`;
      }
    }
    out("");
  }

  out("=== result ===");
  for (const outcome of outcomes) {
    out(field(`${outcome.role} authority`, summarise(outcome)));
  }
  if (!send) {
    out("DRY RUN: nothing was signed, nothing was sent.");
  }
  const exitCode: 0 | 1 | 2 = outcomes.some(
    (o) =>
      o.kind === "failed" ||
      o.kind === "not-attempted" ||
      (o.kind === "registered" && o.receiptPath === null),
  )
    ? 1
    : outcomes.some((o) => o.kind === "needs-attention")
      ? 2
      : 0;
  return { roles: outcomes, exitCode };

  // ---------------------------------------------------------------------------

  async function registerOne(role: Role, parties: RegistrationParties): Promise<RoleOutcome> {
    const expected = { address: parties.traderAccount, authority: parties.authority };

    // A. What is at the address now. Anyone can pre-register it.
    const current = await at("read-chain", () =>
      rpc.getAccount(parties.traderAccount, "confirmed"),
    );
    const state = inspectTraderAccount(current.account, expected);
    out(field("on chain now", `${describeState(state)} (slot ${current.slot})`));
    if (state.kind === "registered") {
      for (const line of headerLines(state.header)) {
        out(line);
      }
      if (state.problems.length === 0) {
        out(field("result", "SKIPPED: already registered and activated, nothing to pay"));
        return { role, kind: "already-registered" };
      }
    }
    if (state.kind !== "absent") {
      const reason = describeState(state);
      out(field("result", "NEEDS ATTENTION: the address is occupied, registration skipped"));
      out("  This tool only signs the two-instruction registration of an account that does not");
      out("  exist yet. See RUNBOOK.md: When something fails, The account already exists.");
      return { role, kind: "needs-attention", reason };
    }

    // B. Phoenix builds; the allowlist decides.
    const buildResponse = await at("build", () =>
      api.buildRegisterIxs({ traderAuthority: parties.authority, txFeePayer: parties.feePayer }),
    );
    const instructions = await at("validate", () =>
      validateBuildRegisterResponse(buildResponse, parties),
    );
    out(
      field(
        "Phoenix API response",
        `accepted by the allowlist: exactly ${instructions.length} instructions, both on Phoenix`,
      ),
    );

    // C. The transaction, re-checked on its compiled bytes.
    const lifetime = await at("assemble", () => rpc.getLatestBlockhash("finalized"));
    const assembled = await at("assemble", () =>
      assembleRegisterTransaction(instructions, parties, lifetime),
    );
    describeTransaction(assembled, parties);

    // D. Simulation, unless the fee payer cannot pay.
    const payer = await at("funding", () => rpc.getAccount(parties.feePayer, "confirmed"));
    const funding = await at("funding", () =>
      classifyFeePayer(payer.account, parties.feePayer, bounds),
    );
    if (funding.kind === "unfunded") {
      if (send) {
        throw new StageFailure(
          "funding",
          new AccountStateError(
            `the fee payer holds ${formatSol(funding.lamports)} SOL, less than the ${formatSol(funding.required)} SOL one registration may cost`,
          ),
        );
      }
      out(
        field(
          "simulation",
          `SKIPPED: the fee payer holds ${formatSol(funding.lamports)} SOL, one registration needs ${formatSol(funding.required)} SOL`,
        ),
      );
      out(field("result", "payer unfunded: validation passed, simulation skipped"));
      return { role, kind: "validated", simulated: false };
    }
    const report = await at("simulate", async () => {
      const simulation = await rpc.simulateTransaction(wireBase64(assembled.transaction), [
        parties.feePayer,
        parties.traderAccount,
      ]);
      return evaluateSimulation({
        simulation,
        staticAccounts: assembled.staticAccounts,
        parties,
        feePayerLamportsBefore: funding.lamports,
        bounds,
        feePayerTokenAccounts,
      });
    });
    describeSimulation(report, bounds);
    out(
      field(
        "cost if sent",
        `${formatSol(report.feePayerDebit)} SOL from ${parties.feePayer} (rent, not recoverable today, plus fee)`,
      ),
    );

    if (!send) {
      out(field("result", "VALIDATED AND SIMULATED: ready to be sent with --send"));
      return { role, kind: "validated", simulated: true };
    }

    // E. Real funds from here.
    const sent = await sendOne(role, parties, assembled);
    out(field("signature", sent.signature));
    out(field("slot", sent.transaction.slot.toString()));
    out(field("confirmation", sent.confirmationStatus));
    out(field("fee paid", `${formatSol(sent.transaction.fee)} SOL`));

    // F. Read the account back from the chain, not from the simulation.
    const after = await at("verify", () => rpc.getAccount(parties.traderAccount, "confirmed"));
    const afterState = inspectTraderAccount(after.account, expected);
    out(field("on chain after", `${describeState(afterState)} (slot ${after.slot})`));
    if (afterState.kind !== "registered") {
      throw new StageFailure(
        "verify",
        new AccountStateError(
          `the transaction is confirmed but the trader account is ${describeState(afterState)}`,
        ),
      );
    }
    for (const line of headerLines(afterState.header)) {
      out(line);
    }
    const problems = freshRegistrationProblems(afterState.header, expected);

    // G. The receipt is written whatever the state: the transaction happened.
    const receipt = buildReceipt({
      writtenAt: deps.now(),
      role,
      derived,
      feePayer: parties.feePayer,
      apiBaseUrl: config.apiBaseUrl,
      buildResponse,
      sendResponse: sent.sendResponse,
      messageSha256: assembled.messageSha256,
      signature: sent.signature,
      confirmationStatus: sent.confirmationStatus,
      transaction: sent.transaction,
      simulation: report,
      traderAfter: {
        slot: after.slot,
        lamports: afterState.lamports,
        dataLength: afterState.dataLength,
        header: afterState.header,
        problems,
      },
    });
    let receiptPath: string | null = null;
    try {
      receiptPath = deps.saveReceipt(receipt);
      out(field("receipt", receiptPath));
    } catch (error: unknown) {
      logger.error({ role, reason: describeError(error) }, "the receipt could not be written");
      out(
        field(
          "receipt",
          `NOT WRITTEN (${describeError(error)}). Its content follows; save it by hand:`,
        ),
      );
      out(JSON.stringify(receipt, null, 2));
    }

    if (problems.length > 0) {
      throw new StageFailure(
        "verify",
        new AccountStateError(
          `the account was registered but is not in the expected state: ${problems.join("; ")}`,
        ),
      );
    }
    out(field("result", "REGISTERED AND ACTIVATED"));
    return {
      role,
      kind: "registered",
      signature: sent.signature,
      slot: sent.transaction.slot,
      receiptPath,
    };
  }

  function describeTransaction(
    assembled: AssembledTransaction,
    parties: RegistrationParties,
  ): void {
    out("transaction that would be signed");
    out(field("fee payer, our only signature", parties.feePayer, 2));
    out(
      field("second signature", `${PHOENIX_ONBOARDER} (Phoenix's onboarder, added by Phoenix)`, 2),
    );
    out(
      field(
        "instruction 0",
        `RegisterTrader on ${PHOENIX_PROGRAM_ID}: creates ${parties.traderAccount} for authority ${parties.authority}, max_positions 128; the fee payer pays the rent`,
        2,
      ),
    );
    out(
      field(
        "instruction 1",
        "SetTraderCapabilitiesDelegated on the same program: activates the account; the fee payer is not one of its accounts",
        2,
      ),
    );
    out(field("accounts in the message", assembled.staticAccounts.length.toString(), 2));
    out(
      field(
        "recent blockhash",
        `${assembled.lifetime.blockhash} (valid until block height ${assembled.lifetime.lastValidBlockHeight.toString()})`,
        2,
      ),
    );
    out(field("message sha256", assembled.messageSha256, 2));
  }

  function describeSimulation(report: SimulationReport, costs: CostBounds): void {
    out(`simulation (slot ${report.slot}, signatures not verified)`);
    out(
      field(
        "outcome",
        `success${report.unitsConsumed === undefined ? "" : `, ${report.unitsConsumed} compute units`}`,
        2,
      ),
    );
    out(
      field(
        "fee payer balance",
        `${formatSol(report.feePayerLamportsBefore)} -> ${formatSol(report.feePayerLamportsAfter)} SOL`,
        2,
      ),
    );
    out(
      field(
        "fee payer debit",
        `${formatSol(report.feePayerDebit)} SOL = rent ${formatSol(costs.rentLamports)} + fee ${formatSol(report.feePayerDebit - costs.rentLamports)}`,
        2,
      ),
    );
    out(
      field(
        "allowed range",
        `[${formatSol(costs.minimumDebit)}, ${formatSol(costs.maximumDebit)}] SOL (rent + fee, margin ${formatSol(costs.marginLamports)})`,
        2,
      ),
    );
    out(
      field(
        "other lamport movements",
        report.allBalancesChecked
          ? `none: only the rent, ${formatSol(report.traderLamports)} SOL, arrives on the trader account`
          : "not reported by this RPC node; the fee payer and the trader account were checked",
        2,
      ),
    );
    out(
      field(
        "token accounts of the fee payer",
        `${report.feePayerTokenAccountCount} found, none in the transaction; no token program runs`,
        2,
      ),
    );
    out(field("programs that run", report.programsInvoked.join(", "), 2));
    out(field("resulting trader account", `${report.traderDataLength} bytes`, 2));
    for (const line of headerLines(report.traderHeader, 4)) {
      out(line);
    }
  }

  async function sendOne(
    role: Role,
    parties: RegistrationParties,
    assembled: AssembledTransaction,
  ): Promise<SendResult> {
    const activeSigner = await at("sign", async () => {
      signer ??= await deps.loadSigner();
      if (signer.address !== parties.feePayer) {
        throw new AccountStateError(
          `the loaded key is ${signer.address}, the validated fee payer is ${parties.feePayer}`,
        );
      }
      return signer;
    });
    const signed = await at("sign", () => activeSigner.sign(assembled.transaction));
    logger.info(
      { role, signature: signed.signature, messageSha256: assembled.messageSha256 },
      "transaction signed by the fee payer; sending to send-register-ixs",
    );
    out(field("signed", `signature ${signed.signature}`));

    let sendResponse: SendRegisterResponse | null = null;
    let sendError: unknown = null;
    try {
      const response = await api.sendRegisterIxs(
        {
          traderAuthority: parties.authority,
          txFeePayer: parties.feePayer,
          transaction: signed.wireBase64,
        },
        async () => (await rpc.getSignatureStatus(signed.signature)) !== null,
      );
      if (response === "landed-without-response") {
        logger.warn({ role }, "the request failed but the transaction is on chain");
      } else {
        sendResponse = response;
        if (response.signature !== signed.signature) {
          logger.error(
            { role, ours: signed.signature, theirs: response.signature },
            "send-register-ixs returned a signature that is not our transaction's",
          );
        }
      }
    } catch (error: unknown) {
      // The transaction may still have been forwarded: its signature is ours, so the chain decides.
      sendError = error;
      logger.error({ role, reason: describeError(error) }, "send-register-ixs failed");
    }

    const definitiveRefusal =
      sendError instanceof HttpError && sendError.status !== 429 && sendError.status < 500;
    if (sendError !== null && definitiveRefusal) {
      if ((await rpc.getSignatureStatus(signed.signature)) === null) {
        throw new StageFailure("send", sendError);
      }
    }
    let status: SignatureStatus;
    try {
      status = await waitForConfirmation(signed.signature, assembled.lifetime.lastValidBlockHeight);
    } catch (error: unknown) {
      // An expiry after a failed request is reported as the request's failure.
      throw new StageFailure(sendError === null ? "confirm" : "send", sendError ?? error);
    }
    const confirmationStatus = await waitForFinalization(signed.signature, status);
    const transaction = await at("confirm", () => fetchTransaction(signed.signature));
    if (transaction.err !== null) {
      throw new StageFailure(
        "confirm",
        new ConfirmationError(
          `the transaction failed on chain: ${JSON.stringify(transaction.err)}`,
        ),
      );
    }
    return { signature: signed.signature, status, confirmationStatus, transaction, sendResponse };
  }

  /** Poll until the signature is confirmed, fails, or its blockhash expires. */
  async function waitForConfirmation(
    signature: string,
    lastValidBlockHeight: bigint,
  ): Promise<SignatureStatus> {
    const deadline = deps.now().getTime() + CONFIRMATION_TIMEOUT_MS;
    for (;;) {
      const status = await rpc.getSignatureStatus(signature);
      if (status !== null) {
        if (status.err !== null) {
          throw new ConfirmationError(
            `the transaction failed on chain: ${JSON.stringify(status.err)}`,
          );
        }
        if (
          status.confirmationStatus === "confirmed" ||
          status.confirmationStatus === "finalized"
        ) {
          return status;
        }
      } else if ((await rpc.getBlockHeight("confirmed")) > lastValidBlockHeight) {
        const last = await rpc.getSignatureStatus(signature);
        if (last === null) {
          throw new ConfirmationError(
            "the blockhash expired and the transaction never appeared on chain: it was not executed and cannot be any more",
          );
        }
        continue;
      }
      if (deps.now().getTime() > deadline) {
        throw new ConfirmationError(
          `no confirmation after ${CONFIRMATION_TIMEOUT_MS / 1000} s; check the signature ${signature} with the status command before doing anything else`,
        );
      }
      await sleep(POLL_INTERVAL_MS);
    }
  }

  /** Best effort: wait up to a minute for finality, and say which level was reached. */
  async function waitForFinalization(
    signature: string,
    first: SignatureStatus,
  ): Promise<Commitment> {
    let latest: Commitment = first.confirmationStatus ?? "confirmed";
    const deadline = deps.now().getTime() + FINALIZATION_WAIT_MS;
    while (latest !== "finalized" && deps.now().getTime() <= deadline) {
      await sleep(POLL_INTERVAL_MS);
      const status = await rpc.getSignatureStatus(signature);
      latest = status?.confirmationStatus ?? latest;
    }
    return latest;
  }

  /** The confirmed transaction; a node can need a moment before it serves it. */
  async function fetchTransaction(signature: string): Promise<ConfirmedTransaction> {
    const deadline = deps.now().getTime() + TRANSACTION_FETCH_TIMEOUT_MS;
    for (;;) {
      const transaction = await rpc.getTransaction(signature, "confirmed");
      if (transaction !== null) {
        return transaction;
      }
      if (deps.now().getTime() > deadline) {
        throw new ConfirmationError(
          `the RPC does not serve the confirmed transaction ${signature} yet; run the status command`,
        );
      }
      await sleep(POLL_INTERVAL_MS);
    }
  }
}

function summarise(outcome: RoleOutcome): string {
  switch (outcome.kind) {
    case "already-registered":
      return "already registered and activated (skipped)";
    case "needs-attention":
      return `NEEDS ATTENTION: ${outcome.reason}`;
    case "validated":
      return outcome.simulated
        ? "validated and simulated"
        : "payer unfunded: validation passed, simulation skipped";
    case "registered":
      return `REGISTERED, signature ${outcome.signature}, slot ${outcome.slot}${outcome.receiptPath === null ? " (receipt NOT written)" : ""}`;
    case "failed":
      return `FAILED at stage "${outcome.stage}": ${outcome.reason}`;
    case "not-attempted":
      return `not attempted: ${outcome.reason}`;
  }
}
