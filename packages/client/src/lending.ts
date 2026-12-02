/**
 * The lender pool's books as numbers a page can show (docs/contracts/program-interface.md,
 * "Lender pool"). Every function reads the pool as of its last accrual: interest accrued since
 * then is added by the program at the next `lend` or `redeem`.
 */

import type { Pool } from "./accounts.ts";

const WAD = 10n ** 18n;
const BPS = 10_000n;
/** Virtual shares against one virtual atom: the first-deposit inflation guard. */
const VIRTUAL_SHARES = 1_000n;

type Ledger = Pool["ledger"];

const ceilDiv = (numerator: bigint, denominator: bigint): bigint =>
  (numerator + denominator - 1n) / denominator;

/** Lenders' assets `A` in atoms × WAD: `cash · WAD + debt − reserve`. */
function assetsScaled(ledger: Ledger): bigint {
  return ledger.cash * WAD + ledger.totalDebtShares * ledger.borrowIndex - ledger.reserveScaled;
}

/** Shares minted by `lend(amount)`: `floor(amount · (S + 1000) / (ceil(A) + 1))`. */
export function sharesForLend(ledger: Ledger, amount: bigint): bigint {
  return (
    (amount * (ledger.totalShares + VIRTUAL_SHARES)) / (ceilDiv(assetsScaled(ledger), WAD) + 1n)
  );
}

/** USDC atoms paid by `redeem(shares)`: `floor(shares · (floor(A) + 1) / (S + 1000))`. */
export function atomsForRedeem(ledger: Ledger, shares: bigint): bigint {
  return (shares * (assetsScaled(ledger) / WAD + 1n)) / (ledger.totalShares + VIRTUAL_SHARES);
}

/** Utilisation × WAD, rounded up; 0 when the pool holds nothing. */
export function utilisation(ledger: Ledger): bigint {
  const debt = ledger.totalDebtShares * ledger.borrowIndex;
  const total = ledger.cash * WAD + debt;
  return total === 0n ? 0n : ceilDiv(debt * WAD, total);
}

/** Borrow rate in basis points per year, rounded up: base + below·min(U,k)/k + above·(U−k)/(1−k). */
export function borrowRateBps(pool: Pool): bigint {
  const { curve } = pool.lending;
  const u = utilisation(pool.ledger);
  const kink = (BigInt(curve.kinkUtilisationBps) * WAD) / BPS;
  const below = ceilDiv(BigInt(curve.slopeBelowBps) * (u < kink ? u : kink), kink);
  const above = u > kink ? ceilDiv(BigInt(curve.slopeAboveBps) * (u - kink), WAD - kink) : 0n;
  return BigInt(curve.baseRateBps) + below + above;
}

/** Room left under `max_total_lent`, in atoms (0 when the cap is already reached). */
export function lendHeadroom(pool: Pool): bigint {
  const lent = ceilDiv(assetsScaled(pool.ledger), WAD);
  return lent < pool.lending.maxTotalLent ? pool.lending.maxTotalLent - lent : 0n;
}
