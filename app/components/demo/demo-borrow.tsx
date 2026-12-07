"use client";

import { nightSession, sessionState } from "@vigil/client";
import Link from "next/link";
import { useState } from "react";
import type { ReactNode } from "react";

import type { ClockSource } from "../../lib/clock.ts";
import { applyDemo, demoAccount, startingBook } from "../../lib/demo.ts";
import type { DemoAction } from "../../lib/demo.ts";
import { formatUsd } from "../../lib/format.ts";
import { Cards } from "../clock/cards-view.tsx";
import { accountCards, health } from "../clock/cards.ts";
import { Mascot } from "../mascot/mascot.tsx";
import { mascotState } from "../mascot/state.ts";
import { useNow } from "../use-now.ts";
import { AmountForm } from "./amount-form.tsx";
import { useDemoBook } from "./demo-book.tsx";

type Ready = Extract<ClockSource, { status: "ok" }>;

export function DemoBorrow({
  source,
  serverNow,
}: {
  readonly source: Ready;
  readonly serverNow: number;
}): ReactNode {
  const now = useNow(serverNow);
  const first = source.assets[0]?.mint ?? "";
  const [book, setBook] = useDemoBook(startingBook(first));
  const [mint, setMint] = useState(first);
  const state = sessionState(source.calendar, now);
  const account = state === null ? null : demoAccount(book, source.assets, state);
  const uncovered = account !== null && book.debt > 0n && !account.NOW.healthy;

  const act = (action: DemoAction): { ok: boolean; message: string } => {
    const result = applyDemo(book, action, source.assets, state);
    if (result.ok) setBook(result.book);
    return result;
  };

  return (
    <div className="play play-page" data-serious={uncovered || undefined}>
      <header className="sandbox-head">
        <div>
          <p className="chip">Demo account, fictional: nothing is signed or sent</p>
          <h1>Borrow</h1>
          <p>Deposit a stock token, borrow USDC against it, pay it back.</p>
        </div>
        <Mascot
          state={mascotState(
            state?.session ?? null,
            state?.pre ?? false,
            uncovered ? "uncovered" : book.debt === 0n ? "nothing" : "covered",
          )}
        />
      </header>
      {account === null ? (
        <p className="error">
          The calendar does not cover this instant, so no session is assumed. Borrowing is frozen.
        </p>
      ) : (
        <>
          {uncovered && (
            <p className="error" role="alert">
              This account is not covered: debt is above its maintenance credit. Repay or deposit.
            </p>
          )}
          <div className="life">
            <p>
              Account health:{" "}
              <strong>
                {book.debt === 0n ? "nothing borrowed" : uncovered ? "not covered" : "covered"}
              </strong>
              <span className="figures">
                debt {formatUsd(book.debt)}, wallet {formatUsd(book.wallet)}
              </span>
            </p>
            {book.debt > 0n && (
              <meter min={0} max={1} value={health(account)} aria-label="Health" />
            )}
          </div>
          <Cards
            cards={accountCards(account, nightSession(source.calendar, now))}
            unit="of your credit"
            notes={[null, null, null]}
          />
        </>
      )}

      <section>
        <h2>1. Collateral</h2>
        <fieldset className="pills">
          <legend className="sr-only">Token</legend>
          {source.assets.map((asset) => (
            <label key={asset.mint} className="pill">
              <input
                type="radio"
                name="collateral"
                checked={asset.mint === mint}
                onChange={() => {
                  setMint(asset.mint);
                }}
              />
              <span>
                {asset.token}
                {(book.collateral[asset.mint] ?? 0n) > 0n &&
                  ` · ${formatUsd(book.collateral[asset.mint] ?? 0n)}`}
              </span>
            </label>
          ))}
        </fieldset>
        <AmountForm
          label="Collateral value in USD"
          actions={[
            { id: "deposit", name: "Deposit" },
            { id: "withdraw", name: "Withdraw" },
          ]}
          onAct={(id, amount) => act({ kind: id as "deposit" | "withdraw", mint, amount })}
        />
      </section>

      <section>
        <h2>2. USDC</h2>
        <AmountForm
          label="USDC amount"
          actions={[
            { id: "borrow", name: "Borrow" },
            { id: "repay", name: "Repay" },
          ]}
          onAct={(id, amount) => act({ kind: id as "borrow" | "repay", amount })}
        />
      </section>

      <p className="actions">
        <button
          type="button"
          className="link"
          onClick={() => {
            setBook(null);
          }}
        >
          Reset the demo
        </button>
        <Link href="/app">See it on the clock</Link>
      </p>
    </div>
  );
}
