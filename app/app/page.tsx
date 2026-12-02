import type { ReactNode } from "react";

import { MarginPanel } from "../components/margin-panel.tsx";
import { fetchPool } from "../lib/chain.ts";
import { formatUsdc, shortAddress } from "../lib/format.ts";

// The pool is read on every request: the page shows live state.
export const dynamic = "force-dynamic";

export default async function Home(): Promise<ReactNode> {
  const { account: pool, address } = await fetchPool();
  return (
    <>
      <section>
        <h2>Pool</h2>
        {pool === null ? (
          <p className="muted">
            No pool at {shortAddress(address)}: the program is not deployed here yet.
          </p>
        ) : (
          <dl>
            <dt>Pool account</dt>
            <dd>{shortAddress(address)}</dd>
            <dt>USDC cash</dt>
            <dd>{formatUsdc(pool.ledger.cash)}</dd>
            <dt>Lender shares</dt>
            <dd>{pool.ledger.totalShares.toString()}</dd>
            <dt>Deposits</dt>
            <dd>{pool.depositsPaused ? "paused" : "open"}</dd>
            <dt>Borrowing</dt>
            <dd>{pool.borrowingPaused ? "paused" : "open"}</dd>
          </dl>
        )}
      </section>
      <section>
        <h2>Your margin account</h2>
        <MarginPanel />
      </section>
    </>
  );
}
