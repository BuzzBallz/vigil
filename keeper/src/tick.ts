import type { Logger } from "pino";

import { accrueDue } from "./accrue.ts";
import type { Chain } from "./chain.ts";
import { describeError } from "./errors.ts";
import type { KeeperState } from "./state.ts";

/** `rebalance_hedge` refuses with 6096 when neither the size nor the margin has to move. */
const NOTHING_TO_MOVE = 6096;

/** One pass over what the keeper watches. Returns the state to persist. */
export async function tick(
  chain: Chain,
  log: Logger,
  previous: KeeperState | null,
  accrueIntervalS: number,
): Promise<KeeperState> {
  const nowS = await chain.nowS();
  let lastAccrualSimulatedS = previous?.lastAccrualSimulatedS ?? null;
  const found = await chain.readPool();
  if (found === null) {
    log.warn("no pool at the program's address: nothing to watch");
  } else if (accrueDue(found.pool, nowS, accrueIntervalS)) {
    const result = await chain.simulateAccrue(found.address);
    log[result.ok ? "info" : "error"](
      { pool: found.address, ...result, unitsConsumed: result.unitsConsumed?.toString() },
      "accrue simulated (not sent: simulation-only mode)",
    );
    lastAccrualSimulatedS = nowS;
  } else {
    log.debug({ pool: found.address }, "no accrual due");
  }
  if (found !== null) {
    const results = await chain
      .simulateRebalances(found.address, found.pool)
      .catch((error: unknown) => {
        log.error({ error: describeError(error) }, "rebalance pass failed");
        return [];
      });
    for (const result of results) {
      const nothingToMove = result.code === NOTHING_TO_MOVE;
      log[result.ok || nothingToMove ? "info" : "warn"](
        {
          marginAccount: result.marginAccount,
          mint: result.mint,
          ok: result.ok,
          code: result.code,
          failure: result.failure,
          unitsConsumed: result.unitsConsumed?.toString(),
        },
        nothingToMove
          ? "hedge already at target (simulation)"
          : "rebalance_hedge simulated (not sent: simulation-only mode)",
      );
    }
  }
  if (found !== null) {
    const probes = await chain
      .probeLiquidations(found.address, found.pool)
      .catch((error: unknown) => {
        log.error({ error: describeError(error) }, "liquidation pass failed");
        return [];
      });
    for (const probe of probes) {
      log[probe.status === "healthy" ? "info" : "warn"](
        { ...probe },
        {
          healthy: "account healthy",
          liquidatable:
            "account below maintenance: liquidate would be accepted (simulation-only mode)",
          unknown:
            "liquidation probe failed after the health gate or before it: health not established",
          failed:
            "liquidation probe could not be built or sent to simulation: health not established",
        }[probe.status],
      );
    }
  }
  return { lastTickS: nowS, lastAccrualSimulatedS };
}
