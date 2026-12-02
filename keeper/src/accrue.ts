import type { Pool } from "@vigil/client";

/**
 * Interest only moves when something accrues it: with debt outstanding, an accrual is due once
 * `intervalS` seconds passed since the last one. Without debt there is nothing to accrue.
 */
export function accrueDue(pool: Pool, nowS: number, intervalS: number): boolean {
  return (
    pool.ledger.totalDebtShares > 0n &&
    BigInt(nowS) - pool.ledger.lastAccrualTs >= BigInt(intervalS)
  );
}
