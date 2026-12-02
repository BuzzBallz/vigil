import { borrowRateBps, lendHeadroom, utilisation } from "@vigil/client";
import type { ReactNode } from "react";

import { LendPanel } from "../../components/lend/lend-panel.tsx";
import { fetchPool } from "../../lib/chain.ts";
import { formatUsdc, shortAddress } from "../../lib/format.ts";

export const dynamic = "force-dynamic";

const percent = (bps: bigint): string => `${(Number(bps) / 100).toFixed(2)}%`;

export default async function Lend(): Promise<ReactNode> {
  const { account: pool, address } = await fetchPool();
  return (
    <>
      <section>
        <h2>Lender pool</h2>
        {pool === null ? (
          <p className="muted">
            No pool at {shortAddress(address)}: the program is not deployed here yet.
          </p>
        ) : (
          <>
            <dl>
              <dt>USDC cash</dt>
              <dd>{formatUsdc(pool.ledger.cash)}</dd>
              <dt>Utilisation</dt>
              <dd>{percent(utilisation(pool.ledger) / 10n ** 14n)}</dd>
              <dt>Borrow rate</dt>
              <dd>{percent(borrowRateBps(pool))} per year</dd>
              <dt>Room under the lending cap</dt>
              <dd>
                {formatUsdc(lendHeadroom(pool))} of {formatUsdc(pool.lending.maxTotalLent)} USDC
              </dd>
            </dl>
            <p className="muted">
              The pool is allowlisted ({pool.guarded ? "guard on" : "guard off"}) and capped: a
              deposit above the cap is refused, and redeeming is never blocked by the cap.
              {pool.depositsPaused && " Deposits are paused."} Figures are as of the last accrual.
            </p>
          </>
        )}
      </section>
      <section>
        <h2>Your position</h2>
        <LendPanel />
      </section>
    </>
  );
}
