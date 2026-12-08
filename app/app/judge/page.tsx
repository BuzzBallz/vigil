import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { nightSession } from "@vigil/client";
import type { Session } from "@vigil/client";
import type { Metadata } from "next";
import type { ReactNode } from "react";

import { accountFigures, Figures, Freeze } from "../../components/clock/figures.tsx";
import { DemoLookup } from "../../components/demo/demo-lookup.tsx";
import { Simulator } from "../../components/judge/simulator.tsx";
import { ProgramLine } from "../../components/terminal/program-line.tsx";
import { fetchAccountClock, fetchPool } from "../../lib/chain.ts";
import { loadClock } from "../../lib/clock.ts";
import { formatNewYork, formatUsd, shortAddress } from "../../lib/format.ts";
import { LAUNCH_OWNER } from "../../lib/launch.ts";
import { readMainnetTransactions } from "../../lib/mainnet-receipts.ts";
import { tokenOf } from "../../lib/tokens.ts";
import { currentView } from "../../lib/view-server.ts";

export const dynamic = "force-dynamic";
export const metadata: Metadata = { title: "Judge mode" };

function parseOwner(raw: string): Address | null {
  try {
    return address(raw);
  } catch {
    return null;
  }
}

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
        <p className="chip">Live account, valued by the program. Nothing is sent.</p>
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
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Collateral</th>
                <th>Value</th>
                <th>Initial credit</th>
                <th>Hedged by the program</th>
              </tr>
            </thead>
            <tbody>
              {view.positions.map((position) => (
                <tr key={position.mint}>
                  <th scope="row">{tokenOf(position.mint)}</th>
                  <td className="figures">{formatUsd(position.value)}</td>
                  <td className="figures">{formatUsd(position.creditInit)}</td>
                  <td className="figures">{formatUsd(position.hedged)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </>
    );
  } catch (error: unknown) {
    return <p className="error">This account is not available: {String(error)}</p>;
  }
}

async function Transactions(): Promise<ReactNode> {
  const transactions = await readMainnetTransactions();
  return (
    <section>
      <h2>What ran on mainnet</h2>
      <ProgramLine />
      <div className="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Step</th>
              <th>Amount</th>
              <th>Transaction</th>
              <th>Receipt</th>
            </tr>
          </thead>
          <tbody>
            {transactions.map((entry) => (
              <tr key={entry.signature}>
                <th scope="row">{entry.label}</th>
                <td className="figures">{entry.amount ?? ""}</td>
                <td>
                  <a href={`https://solscan.io/tx/${entry.signature}`}>
                    {shortAddress(entry.signature)}
                  </a>
                </td>
                <td>
                  <a href={`/receipts/${entry.file.replace(/^docs\/receipts\/|\.json$/g, "")}`}>
                    receipt
                  </a>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

export default async function Judge({
  searchParams,
}: {
  readonly searchParams: Promise<Record<string, string | string[] | undefined>>;
}): Promise<ReactNode> {
  const raw = (await searchParams)["owner"];
  const text = typeof raw === "string" ? raw.trim() : "";
  const owner = parseOwner(text === "" ? LAUNCH_OWNER : text);
  const [{ account: pool, address: poolAddress }, clock, view] = await Promise.all([
    fetchPool(),
    loadClock(),
    currentView(),
  ]);
  const night =
    clock.status === "ok" ? nightSession(clock.calendar, Math.floor(Date.now() / 1000)) : null;

  return (
    <>
      <h1>Judge mode</h1>
      <p>No wallet needed. This page reads the chain and simulates: nothing here signs.</p>

      {pool !== null && <Transactions />}

      <section>
        <h2>Live pool</h2>
        {pool === null ? (
          <p className="error">
            No pool could be read at {shortAddress(poolAddress)}: the chain read failed, so there is
            no live state to show. The simulator below runs on Vigil&apos;s calibration.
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
        {pool !== null && pool.ledger.totalShares === 0n && (
          <p className="muted">
            The pool is empty: the guarded launch was exited on 7 December 2026, and everything was
            repaid and withdrawn. What it moved is in the table of transactions below, each with its
            amount and its receipt.
          </p>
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
          {owner === null && <p className="error">Not a Solana address.</p>}
          {text === "" && (
            <p className="muted">
              Shown by default: the account of the guarded launch, {shortAddress(LAUNCH_OWNER)}. It
              holds nothing since the exit of 7 December; the transactions below show what it held.
            </p>
          )}
          {owner !== null && <Account owner={owner} night={night} />}
        </section>
      )}

      {view === "demo" && pool === null && clock.status === "ok" && (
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
