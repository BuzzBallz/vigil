import type { Logger } from "pino";

import { accrueDue } from "./accrue.ts";
import type { Chain } from "./chain.ts";
import type { KeeperState } from "./state.ts";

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
  return { lastTickS: nowS, lastAccrualSimulatedS };
}
