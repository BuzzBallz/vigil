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
    figure("Room under the cap", "what can still be deposited", (p) => formatUsd(lendHeadroom(p))),
    figure("USDC in the pool", "available to redeem or borrow", (p) => formatUsd(p.ledger.cash)),
  ];
}

export default async function Lend(): Promise<ReactNode> {
  const { account: pool, address } = await fetchPool();
  const clock = DEMO && pool === null ? await loadClock() : null;
  const firstMint = clock?.status === "ok" ? clock.assets[0]?.mint : undefined;
  return (
    <>
      <h1>Lend</h1>
      <p>Deposit USDC into the pool that borrowers draw from, and receive shares of it.</p>
      {pool === null && (
        <p className="error">
          No pool at {shortAddress(address)}: the program is not deployed on mainnet yet.{" "}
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
        {pool !== null && (
          <p className="muted">
            Lending cap {formatUsd(pool.lending.maxTotalLent)}. Allowlist{" "}
            {pool.guarded ? "on" : "off"}. Deposits {pool.depositsPaused ? "paused" : "open"}.
            Figures are as of the last accrual.
          </p>
        )}
      </section>

      {pool !== null && (
        <section>
          <h2>Your position</h2>
          <LendPanel />
        </section>
      )}

      <section>
        <h2>Before you lend</h2>
        <ul>
          <li>
            Redeeming is limited by the USDC actually in the pool. While it is lent out, a
            redemption can be refused.
          </li>
          <li>
            Bad debt is absorbed by the reserve first. A loss beyond the reserve reaches lenders.
          </li>
          <li>The lending cap refuses deposits above it. It does not block redeeming.</li>
          <li>The code is not audited, and interest on real debt has not run on mainnet.</li>
        </ul>
        <p>
          <a href={repoFile("docs/pool.md")}>Lender pool receipt, with what it does not prove</a>
        </p>
      </section>
    </>
  );
}
