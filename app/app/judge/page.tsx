import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { nightSession } from "@vigil/client";
import type { Session } from "@vigil/client";
import type { Metadata } from "next";
import type { ReactNode } from "react";

import riskParams from "../../../risk/out/risk-params.json";
import { accountFigures, Figures, Freeze } from "../../components/clock/figures.tsx";
import { DemoLookup } from "../../components/demo/demo-lookup.tsx";
import { Simulator } from "../../components/judge/simulator.tsx";
import { fetchAccountClock, fetchPool } from "../../lib/chain.ts";
import { loadClock } from "../../lib/clock.ts";
import { DEMO } from "../../lib/demo.ts";
import { formatNewYork, formatUsd, shortAddress } from "../../lib/format.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Judge mode" };

function parseOwner(raw: string): Address | null {
  try {
    return address(raw);
  } catch {
    return null;
  }
}

const tokenOf = (mint: string): string =>
  riskParams.hashed.assets.find((asset) => asset.mint === mint)?.token ?? shortAddress(mint);

async function Account({
  owner,
  night,
}: {
  readonly owner: Address;
  readonly night: Session | null;
}): Promise<ReactNode> {
  try {
    const clock = await fetchAccountClock(owner);
    if (clock === null) {
      return <p>No margin account for {shortAddress(owner)}.</p>;
    }
    const view = clock.NOW;
    return (
      <>
        <p className="chip">Live account, simulated view_health</p>
        <p className="muted">
          Slot {view.slot.toString()}, {formatNewYork(Number(view.unixTimestamp))}
        </p>
        <Freeze flags={view.flags} />
        <Figures figures={accountFigures(clock, night)} />
        <dl>
          <dt>Debt</dt>
          <dd>{formatUsd(view.debt)}</dd>
          <dt>Hedge account equity</dt>
          <dd>{formatUsd(view.equity)}</dd>
          <dt>Healthy at maintenance</dt>
          <dd>{view.healthy ? "yes" : "no"}</dd>
          <dt>Phoenix linked</dt>
          <dd>{view.linked ? "yes" : "no"}</dd>
        </dl>
        <table>
          <thead>
            <tr>
              <th>Collateral</th>
              <th>Value</th>
              <th>Initial credit</th>
            </tr>
          </thead>
          <tbody>
            {view.positions.map((position) => (
              <tr key={position.mint}>
                <th scope="row">{tokenOf(position.mint)}</th>
                <td className="figures">{formatUsd(position.value)}</td>
                <td className="figures">{formatUsd(position.creditInit)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </>
    );
  } catch (error: unknown) {
    return <p className="error">This account is not available: {String(error)}</p>;
  }
}

export default async function Judge({
  searchParams,
}: {
  readonly searchParams: Promise<Record<string, string | string[] | undefined>>;
}): Promise<ReactNode> {
  const raw = (await searchParams)["owner"];
  const text = typeof raw === "string" ? raw.trim() : "";
  const owner = parseOwner(text);
  const [{ account: pool, address: poolAddress }, clock] = await Promise.all([
    fetchPool(),
    loadClock(),
  ]);
  const night =
    clock.status === "ok" ? nightSession(clock.calendar, Math.floor(Date.now() / 1000)) : null;

  return (
    <>
      <h1>Judge mode</h1>
      <p>No wallet needed. This page reads the chain and simulates: nothing here signs.</p>

      <section>
        <h2>Live pool</h2>
        {pool === null ? (
          <p className="error">
            No pool at {shortAddress(poolAddress)}: the program is not deployed on mainnet yet, so
            there is no live state to show. The simulator below runs on the repository&apos;s
            calibration.
          </p>
        ) : (
          <dl>
            <dt>Pool account</dt>
            <dd title={poolAddress}>{shortAddress(poolAddress)}</dd>
            <dt>USDC cash</dt>
            <dd>{formatUsd(pool.ledger.cash)}</dd>
            <dt>Lender shares</dt>
            <dd>{pool.ledger.totalShares.toString()}</dd>
            <dt>Debt shares</dt>
            <dd>{pool.ledger.totalDebtShares.toString()}</dd>
            <dt>Deposits</dt>
            <dd>{pool.depositsPaused ? "paused" : "open"}</dd>
            <dt>Borrowing</dt>
            <dd>{pool.borrowingPaused ? "paused" : "open"}</dd>
          </dl>
        )}
      </section>

      {pool !== null && (
        <section>
          <h2>Look up an account</h2>
          <form method="get" className="row">
            <input
              name="owner"
              aria-label="Owner address"
              placeholder="Owner address"
              defaultValue={text}
              className="address"
            />
            <button type="submit">Look up</button>
          </form>
          {text !== "" && owner === null && <p className="error">Not a Solana address.</p>}
          {owner !== null && <Account owner={owner} night={night} />}
        </section>
      )}

      {DEMO && pool === null && clock.status === "ok" && (
        <section>
          <h2>Look up an account</h2>
          <DemoLookup source={clock} serverNow={Math.floor(Date.now() / 1000)} night={night} />
        </section>
      )}

      <section>
        <h2>Portfolio simulator</h2>
        {clock.status === "ok" ? (
          <Simulator assets={clock.assets} night={night} />
        ) : (
          <p className="error">{clock.reason}</p>
        )}
      </section>
    </>
  );
}
