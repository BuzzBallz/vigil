import type { Metadata } from "next";
import type { ReactNode } from "react";

import { DemoLend } from "../../components/demo/demo-lend.tsx";
import { LendDesk } from "../../components/lend/lend-desk.tsx";
import { fetchPool } from "../../lib/chain.ts";
import { loadClock } from "../../lib/clock.ts";
import { shortAddress } from "../../lib/format.ts";
import { poolFigures } from "../../lib/lend-desk.ts";
import { currentView } from "../../lib/view-server.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Lend" };

export default async function Lend(): Promise<ReactNode> {
  const { account: pool, address } = await fetchPool();
  const clock = (await currentView()) === "demo" ? await loadClock() : null;
  const firstMint = clock?.status === "ok" ? clock.assets[0]?.mint : undefined;
  const before = (
    <section>
      <h2>Before you lend</h2>
      <ul>
        <li>
          Redeeming depends on the USDC in the pool. It can be refused while the pool is lent out.
        </li>
        <li>Bad debt hits the reserve first. A larger loss reaches lenders.</li>
        <li>Deposits stop at the cap. The cap never blocks redeeming.</li>
        <li>Not audited. Interest has only run on mainnet at tiny sizes.</li>
      </ul>
      <p>
        <a href={"/receipts/pool"}>Lender pool receipt</a>
      </p>
    </section>
  );
  return (
    <>
      <h1>Lend</h1>
      <p>Deposit USDC into the pool borrowers draw from. You receive shares of it.</p>
      {pool === null && (
        <p className="error">
          No pool found at {shortAddress(address)}.{" "}
          {firstMint === undefined ? "There is nothing to deposit into." : "Try the demo below."}
        </p>
      )}

      {firstMint === undefined ? (
        <LendDesk initial={pool === null ? null : poolFigures(pool)}>{before}</LendDesk>
      ) : (
        <>
          <section>
            <h2>Pool now</h2>
            <DemoLend firstMint={firstMint} />
          </section>
          {before}
        </>
      )}
    </>
  );
}
