/**
 * One pass of the liquidator: read the pool, list every margin account, decide each one, log one
 * line per decision. A failing account is logged and the pass goes on; a pass that cannot read
 * the pool or the account list fails as a whole (the caller logs it and waits for the next tick).
 */

import type { Logger } from "pino";

import { describeError } from "../src/errors.ts";
import { poolState, processAccount } from "./account.ts";
import type { AccountOutcome, AccountStatus, Context } from "./account.ts";
import { NO_TABLE, checkLookupTable } from "./lookup.ts";
import type { TableStatus } from "./lookup.ts";
import { jsonSafe } from "./receipts.ts";

export interface PassSummary {
  readonly poolFound: boolean;
  readonly accounts: number;
  readonly byStatus: Readonly<Record<AccountStatus, number>>;
}

const MESSAGES: Readonly<Record<AccountStatus, string>> = {
  skipped: "account skipped",
  healthy: "account healthy (liquidate refused 6115)",
  waiting: "account below maintenance or not, liquidation not possible now: waiting",
  unknown: "liquidation probe failed for a reason the bot does not read: health not established",
  refused: "account liquidatable, liquidation not sent",
  would_liquidate: "liquidation planned (simulation only: nothing signed or sent)",
  liquidated: "liquidation confirmed",
  failed: "decision failed",
};

const LEVELS: Readonly<Record<AccountStatus, "debug" | "info" | "warn" | "error">> = {
  skipped: "debug",
  healthy: "info",
  waiting: "info",
  unknown: "warn",
  refused: "info",
  would_liquidate: "info",
  liquidated: "info",
  failed: "error",
};

/** The one log line of a decision. */
export function logDecision(
  log: Logger,
  mode: "simulate" | "send",
  decision: AccountOutcome,
): void {
  const hedgeInSimulation = decision.hedges.some((h) => h.status === "would_be_accepted");
  const message = hedgeInSimulation
    ? `${MESSAGES[decision.status]}; a rebalance_hedge would be accepted first and the plan is on the state before it (two simulations cannot be chained)`
    : MESSAGES[decision.status];
  log[LEVELS[decision.status]](
    jsonSafe({
      mode,
      marginAccount: decision.marginAccount,
      mint: decision.mint,
      status: decision.status,
      reason: decision.reason,
      note: decision.note,
      failure: decision.failure,
      positions: decision.positions.map((p) => ({
        slot: p.slot,
        mint: p.mint,
        verdict: p.verdict,
      })),
      hedges: decision.hedges,
      plan:
        decision.plan === null
          ? null
          : {
              exitSlot: decision.plan.exitSlot,
              exitKind: decision.plan.exitKind,
              cap: decision.plan.cap,
              repay: decision.plan.repay,
              limitedBy: decision.plan.limitedBy,
              capMarginBps: decision.plan.capMarginBps,
              seized: decision.plan.event.seized,
              restoresInitial: decision.plan.event.restoresInitial,
              debtAfter: decision.plan.event.debtAfter,
              profit: decision.plan.profit,
              minProfit: decision.plan.minProfit,
              feeLamports: decision.plan.feeLamports,
              collateralAccountCreated: decision.plan.collateralAccountCreated,
              rentLockedLamports: decision.plan.rentLockedLamports,
              unitsConsumed: decision.plan.unitsConsumed,
              computeUnitLimit: decision.plan.computeUnitLimit,
              sizeBytes: decision.plan.sizeBytes,
              sizeWithoutTable: decision.plan.sizeWithoutTable,
              lookupTable: decision.plan.lookupTable,
              accountCount: decision.plan.accountCount,
            },
      trim: decision.trim,
      signature: decision.signature,
      receipt: decision.receipt,
    }) as object,
    message,
  );
}

function emptyCounts(): Record<AccountStatus, number> {
  return {
    skipped: 0,
    healthy: 0,
    waiting: 0,
    unknown: 0,
    refused: 0,
    would_liquidate: 0,
    liquidated: 0,
    failed: 0,
  };
}

/**
 * The configured lookup table as of this pass: read, checked (owner, layout, active, not extended
 * in the current slot). A table that is not usable is logged at ERROR; the pass goes on and every
 * transaction that needs a table is refused with the reason.
 */
export async function lookupTableStatus(ctx: Context): Promise<TableStatus> {
  const configured = ctx.settings.lookupTable;
  if (configured === null) {
    return NO_TABLE;
  }
  const [[account], slot] = await Promise.all([
    ctx.chain.readAccounts([configured]),
    ctx.chain.currentSlot(),
  ]);
  const status = checkLookupTable(configured, account ?? null, slot);
  if (status.kind === "refused") {
    ctx.log.error(
      { lookupTable: configured, reason: status.reason },
      "lookup table not usable: transactions that need it are refused this pass",
    );
  } else if (status.kind === "ready") {
    ctx.log.debug(
      { lookupTable: configured, addresses: status.table.addresses.length },
      "lookup table ready",
    );
  }
  return status;
}

export async function runPass(ctx: Context): Promise<PassSummary> {
  const byStatus = emptyCounts();
  const found = await ctx.chain.readPool();
  if (found === null) {
    ctx.log.warn(
      { programId: ctx.chain.programId },
      "no pool at the program's address: nothing to watch",
    );
    return { poolFound: false, accounts: 0, byStatus };
  }
  const table = await lookupTableStatus(ctx);
  const state = await poolState(
    ctx.settings.liquidator,
    found.address,
    found.pool,
    ctx.chain.programId,
    table,
  );
  const accounts = await ctx.chain.listMarginAccounts();
  for (const raw of accounts) {
    let decision: AccountOutcome;
    try {
      decision = await processAccount(ctx, state, raw);
    } catch (error: unknown) {
      byStatus.failed += 1;
      ctx.log.error(
        {
          mode: ctx.settings.mode,
          marginAccount: raw.address,
          status: "failed",
          reason: "EXCEPTION",
          error: describeError(error),
        },
        MESSAGES.failed,
      );
      continue;
    }
    byStatus[decision.status] += 1;
    logDecision(ctx.log, ctx.settings.mode, decision);
  }
  ctx.log.info({ accounts: accounts.length, byStatus }, "pass done");
  return { poolFound: true, accounts: accounts.length, byStatus };
}
