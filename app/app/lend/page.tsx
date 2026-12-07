import { borrowRateBps, lendHeadroom, utilisation } from "@vigil/client";
import type { Pool } from "@vigil/client";
import type { Metadata } from "next";
import type { ReactNode } from "react";

import { Figures } from "../../components/clock/figures.tsx";
import type { Figure } from "../../components/clock/figures.tsx";
import { DemoLend } from "../../components/demo/demo-lend.tsx";
import { LendPanel } from "../../components/lend/lend-panel.tsx";
import { fetchPool } from "../../lib/chain.ts";
import { loadClock } from "../../lib/clock.ts";
import { DEMO } from "../../lib/demo.ts";
import { formatBps, formatUsd, shortAddress } from "../../lib/format.ts";
import { repoFile } from "../../lib/repo.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Lend" };

function poolFigures(pool: Pool | null): Figure[] {
  const figure = (label: string, note: string, read: (pool: Pool) => string): Figure => ({
    label,
    note,
    value: pool === null ? "not available" : read(pool),
  });
  return [
    figure("Utilisation", "debt over cash plus debt", (p) =>
      formatBps(Number(utilisation(p.ledger) / 10n ** 14n)),
    ),
    figure("Borrow rate", "per year, paid by borrowers", (p) =>
      formatBps(Number(borrowRateBps(p))),
    ),
    figure("Room under the cap", "cap minus what lenders are owed, reserve included", (p) =>
      formatUsd(lendHeadroom(p)),
    ),
    figure("USDC in the pool", "available to redeem or borrow", (p) => formatUsd(p.ledger.cash)),
  ];
}

export default async function Lend(): Promise<ReactNode> {
  const { account: pool, address } = await fetchPool();
  const clock = DEMO ? await loadClock() : null;
  const firstMint = clock?.status === "ok" ? clock.assets[0]?.mint : undefined;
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

      <section>
        <h2>Pool now</h2>
        {firstMint === undefined ? (
          <Figures figures={poolFigures(pool)} />
        ) : (
          <DemoLend firstMint={firstMint} />
        )}
        {pool !== null && firstMint === undefined && (
          <p className="muted">
            Lending cap {formatUsd(pool.lending.maxTotalLent)}. Allowlist{" "}
            {pool.guarded ? "on" : "off"}. Deposits {pool.depositsPaused ? "paused" : "open"}.
            Figures date from the last interest update.
          </p>
        )}
      </section>

      {pool !== null && firstMint === undefined && (
        <section>
          <h2>Your position</h2>
          <LendPanel />
        </section>
      )}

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
          <a href={repoFile("docs/pool.md")}>Lender pool receipt</a>
        </p>
      </section>
    </>
  );
}
