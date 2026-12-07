"use client";

import { creditForRows, nightSession, parseUsdc, sessionState } from "@vigil/client";
import type { RowName, Session } from "@vigil/client";
import Link from "next/link";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import type { ReactNode } from "react";

import { fetchAccountClock } from "../../lib/chain.ts";
import { themeFor } from "../../lib/clock.ts";
import type { ClockSource } from "../../lib/clock.ts";
import { DEMO, demoAccount, startingBook } from "../../lib/demo.ts";
import { formatCountdown, formatNewYork, formatUsd } from "../../lib/format.ts";
import { Mascot } from "../mascot/mascot.tsx";
import { mascotState } from "../mascot/state.ts";
import type { Watched } from "../mascot/state.ts";
import { useDemoBook } from "../demo/demo-book.tsx";
import { useNow } from "../use-now.ts";
import { useOwnerRead } from "../use-owner-read.ts";
import { WalletButton } from "../wallet.tsx";
import { LaunchPanel } from "../terminal/launch-panel.tsx";
import { LimitChart } from "../terminal/limit-chart.tsx";
import { MarketBar } from "../terminal/market-bar.tsx";
import { MarketsList } from "../terminal/markets-list.tsx";
import { Tabs } from "../terminal/tabs.tsx";
import { WeightBook } from "../terminal/weight-book.tsx";
import { weightLines } from "../../lib/weight-rows.ts";
import type { LaunchFigures } from "../../lib/launch-figures.ts";
import { Cards } from "./cards-view.tsx";
import { accountCards, health, simulatedCards } from "./cards.ts";
import { Controller } from "./controller.tsx";
import { Dial } from "./dial.tsx";
import { Freeze } from "./figures.tsx";
import { nextChange } from "./next-change.ts";
import { Roll } from "./roll.tsx";
import { NextLine } from "./next-line.tsx";
import type { Segment } from "./segments.ts";
import { SESSION_COPY } from "./session-copy.ts";
import { Sources, SourcesList } from "./sources.tsx";
import { WeekStrip } from "./week-strip.tsx";

type Ready = Extract<ClockSource, { status: "ok" }>;

/** Below zero there is simply nothing to borrow: a smaller deficit is not a higher limit. */
const borrowable = (power: bigint): bigint => (power > 0n ? power : 0n);

const subscribeNever = (): (() => void) => () => undefined;

export function ClockBoard({
  source,
  serverNow,
  launch,
}: {
  readonly source: Ready;
  readonly serverNow: number;
  readonly launch: LaunchFigures | null;
}): ReactNode {
  const now = useNow(serverNow);
  const [book] = useDemoBook(startingBook(source.assets[0]?.mint ?? ""));
  const [mint, setMint] = useState(source.assets[0]?.mint ?? "");
  const [amount, setAmount] = useState("1000");
  const [preview, setPreview] = useState<Segment | null>(null);

  const state = sessionState(source.calendar, now);
  const session = state?.session;
  const shown: Session | undefined = preview?.session ?? session;
  useEffect(() => {
    document.documentElement.dataset["theme"] = themeFor(shown);
  }, [shown]);

  // The visitor's time zone is only known in the browser.
  const inBrowser = useSyncExternalStore(
    subscribeNever,
    () => true,
    () => false,
  );

  // Read again at each boundary.
  const boundary = state?.nextBoundary;
  const read = useOwnerRead(useCallback((owner) => fetchAccountClock(owner), [boundary]));
  const real = read.status === "done" ? read.value : null;
  const [showDemo, setShowDemo] = useState(false);

  if (state === null) {
    return (
      <div className="play play-stopped">
        <Mascot state="neutral" />
        <h1>Session not available</h1>
        <p className="error">
          The calendar does not cover this instant, so no session is assumed. Borrowing is frozen.
        </p>
      </div>
    );
  }

  const asset = source.assets.find((candidate) => candidate.mint === mint);
  const demo = DEMO && showDemo && real === null;
  const account = demo ? demoAccount(book, source.assets, state) : real;
  const watched: Watched =
    account === null && read.status !== "done"
      ? "no-wallet"
      : account === null || account.NOW.debt === 0n
        ? "nothing"
        : account.NOW.healthy
          ? "covered"
          : "uncovered";
  const uncovered = watched === "uncovered";
  const previewing = preview?.session != null && !uncovered;
  const face = previewing
    ? mascotState(preview.session, false, "no-wallet")
    : mascotState(state.session, state.pre, watched);

  const night = nightSession(source.calendar, now);
  const typed = parseUsdc(amount);
  const value = typed === 0n ? null : typed;
  const cards =
    account !== null
      ? accountCards(account, night)
      : asset === undefined
        ? null
        : simulatedCards(asset.weights, value, state, night);
  const figure =
    account !== null
      ? (of: Session): bigint => borrowable(account[of].buyingPower)
      : asset === undefined || value === null
        ? null
        : (of: Session): bigint => creditForRows(asset.weights, [of], value, "initial");
  const nowNote =
    account === null && state.pre
      ? `${SESSION_COPY[state.nextSession].name} weights already count`
      : null;
  const copy = SESSION_COPY[state.session];

  const lines = asset === undefined ? [] : weightLines(asset.weights, value, state);
  const amountFor = (rows: readonly RowName[]): bigint =>
    account !== null
      ? (rows.reduce<bigint | null>((low, row) => {
          const power = borrowable(account[row as Session].buyingPower);
          return low === null || power < low ? power : low;
        }, null) ?? 0n)
      : asset === undefined
        ? 0n
        : creditForRows(asset.weights, rows, value ?? 0n, "initial");
  const sourceLabel =
    account !== null
      ? demo
        ? "Demo account, fictional"
        : "Your account, on chain"
      : asset?.source === "chain"
        ? "Pool, read on chain"
        : "Risk calibration";
  const accountView = (
    <>
      {account === null ? (
        <p className="muted">
          {read.status === "no-wallet"
            ? "Connect a wallet to see your own account."
            : "No margin account found for this wallet."}
        </p>
      ) : (
        <>
          <p className="chip">{demo ? "Demo account, fictional" : "Your margin account"}</p>
          <Freeze flags={account.NOW.flags} />
          <dl className="rows">
            <dt>Debt</dt>
            <dd className="figures">{formatUsd(account.NOW.debt)}</dd>
            <dt>Maintenance cover</dt>
            <dd className="figures">{formatUsd(account.NOW.creditMaint + account.NOW.equity)}</dd>
          </dl>
          {account.NOW.debt > 0n && (
            <meter min={0} max={1} value={health(account)} aria-label="Account health" />
          )}
        </>
      )}
      {read.status === "error" && (
        <p className="error">Your account is not available: {read.message}</p>
      )}
    </>
  );

  return (
    <div className="play term" data-serious={uncovered || undefined}>
      {asset !== undefined && (
        <section className="t-panel t-bar" aria-label="Market">
          <MarketBar
            assets={source.assets}
            asset={asset}
            onMint={setMint}
            state={state}
            now={now}
            night={night}
            lines={lines}
            sourceLabel={sourceLabel}
          />
        </section>
      )}

      <section className="t-panel t-watch" aria-label="Watch">
        <p className="product">
          Borrow USDC against tokenized stocks. Your limit follows the market&apos;s clock, and the
          program hedges before the close.
        </p>
        <header className="t-head">
          <h1>{state.pre ? `${SESSION_COPY[state.nextSession].name} ahead` : copy.title}</h1>
          <p>
            {watched === "nothing"
              ? "Nothing to watch yet."
              : state.pre
                ? `The lower of the two sessions' weights applies from now.`
                : copy.line}
          </p>
        </header>
        <div className="t-scene">
          <Dial calendar={source.calendar} now={now} onPreview={setPreview}>
            {/* Remounted on a new token: the character hops to say it heard. */}
            <div key={mint} className="hop">
              <Mascot state={face} />
            </div>
          </Dial>
          <p className="countdown" aria-live="off">
            {previewing ? (
              <strong>
                Preview: {SESSION_COPY[preview.session].name}, from {formatNewYork(preview.from)}
              </strong>
            ) : (
              <>
                {SESSION_COPY[state.nextSession].name} in{" "}
                <strong className="figures">
                  <Roll text={formatCountdown(state.nextBoundary - now)} />
                </strong>
                <span className="muted figures">
                  {" "}
                  {formatNewYork(state.nextBoundary)}
                  {inBrowser &&
                    ` (${new Date(state.nextBoundary * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })} your time)`}
                </span>
              </>
            )}
          </p>
        </div>
      </section>

      <section className="t-panel t-chart" aria-label="Borrow limit">
        <h2 className="t-title">Borrow limit</h2>
        <LimitChart calendar={source.calendar} now={now} amountFor={amountFor} />
      </section>

      <section className="t-panel t-book" aria-label="Weight book">
        <h2 className="t-title">Weight book</h2>
        <WeightBook lines={lines} />
        <p className="muted">
          Initial sets how much you can borrow. Maintenance sets when an account is liquidated.
        </p>
      </section>

      <section className="t-panel t-markets" aria-label="Markets">
        <h2 className="t-title">Markets</h2>
        <MarketsList
          assets={source.assets}
          mint={mint}
          onMint={setMint}
          calendar={source.calendar}
          state={state}
          now={now}
        />
      </section>

      <section className="t-panel t-ticket" aria-label="Order ticket">
        <h2 className="t-title">Order ticket</h2>
        {DEMO && real === null && (
          <div className="switch" role="group" aria-label="What the limits show">
            {[false, true].map((value) => (
              <button
                key={String(value)}
                type="button"
                aria-pressed={showDemo === value}
                onClick={() => {
                  setShowDemo(value);
                }}
              >
                {value ? "Demo account" : "My simulation"}
              </button>
            ))}
          </div>
        )}
        {uncovered && (
          <p className="error" role="alert">
            Your account is not covered: debt is above its maintenance credit. It can be de-risked.
          </p>
        )}
        {account === null && <Controller amount={amount} onAmount={setAmount} />}
        {cards === null ? (
          <p className="error">No collateral asset is listed: buying power is not available.</p>
        ) : (
          <Cards
            cards={cards}
            unit={account === null ? "of the position" : "of your credit"}
            notes={[
              nowNote,
              night === null
                ? "not covered"
                : cards[0]?.amount !== null && cards[0]?.amount === cards[1]?.amount
                  ? "Same as now: on a weekday the open, extended and night rows share one weight."
                  : null,
              null,
            ]}
          />
        )}
        {figure !== null && (
          <NextLine change={nextChange(source.calendar, now, figure)} now={now} account={account} />
        )}
        <div className="actions">
          {demo ? (
            <Link className="button primary" href="/borrow">
              Borrow in the demo
            </Link>
          ) : read.status === "no-wallet" ? (
            <>
              <WalletButton />
              <Link href="/judge">Try with a portfolio</Link>
            </>
          ) : real === null ? (
            <Link className="button primary" href="/judge">
              Try with a portfolio
            </Link>
          ) : (
            <Link className="button primary" href="/borrow">
              Go to Borrow
            </Link>
          )}
          <Sources source={source} account={demo ? "demo" : real === null ? "none" : "chain"} />
        </div>
      </section>

      <section className="t-panel t-tabs" aria-label="Details">
        <Tabs
          panels={{
            Week: <WeekStrip calendar={source.calendar} now={now} />,
            Account: accountView,
            Launch: <LaunchPanel launch={launch} />,
            Sources: (
              <SourcesList
                source={source}
                account={demo ? "demo" : real === null ? "none" : "chain"}
              />
            ),
          }}
        />
      </section>
    </div>
  );
}
