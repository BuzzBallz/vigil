"use client";

import {
  COLLATERAL_FLAGS,
  creditForRows,
  nightSession,
  parseUsdc,
  sessionState,
} from "@vigil/client";
import type { RowName, Session, SessionState } from "@vigil/client";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import type { ReactNode } from "react";

import { fetchAccountClock } from "../../lib/chain.ts";
import type { AccountClock } from "../../lib/chain.ts";
import { themeFor } from "../../lib/clock.ts";
import type { ClockAsset, ClockSource } from "../../lib/clock.ts";
import { formatBps, formatCountdown, formatNewYork, formatUsd } from "../../lib/format.ts";
import { useOwnerRead } from "../use-owner-read.ts";
import { Ahead } from "./ahead.tsx";
import { SESSION_COPY } from "./session-copy.ts";
import { WeekStrip } from "./week-strip.tsx";

type Ready = Extract<ClockSource, { status: "ok" }>;

interface Figure {
  readonly label: string;
  readonly value: string;
  readonly note: string;
}

function accountFigures(account: AccountClock, night: Session | null): Figure[] {
  const evening = account.EXTENDED.buyingPower;
  const later = night === null ? null : account[night].buyingPower;
  return [
    {
      label: "Buying power now",
      value: formatUsd(account.NOW.buyingPower),
      note: "view_health, as of now",
    },
    {
      label: "Tonight",
      value: later === null ? "not available" : formatUsd(later < evening ? later : evening),
      note: night === null ? "not covered" : `the lower of EXTENDED and ${night}`,
    },
    { label: "This weekend", value: formatUsd(account.WEEKEND.buyingPower), note: "WEEKEND" },
  ];
}

/** Credit of a typed position, or the weight itself while no amount is typed. */
function simulatedFigures(
  asset: ClockAsset,
  value: bigint | null,
  state: SessionState,
  night: Session | null,
): Figure[] {
  const now: RowName[] = state.pre ? [state.session, state.nextSession] : [state.session];
  const figure = (label: string, rows: readonly RowName[]): Figure => {
    // One dollar of the first tier, in micro-USD: the credit it earns is the weight itself.
    const credit = creditForRows(asset.weights, rows, value ?? 1_000_000n, "initial");
    return {
      label,
      value: value === null ? formatBps(Number(credit) / 100) : formatUsd(credit),
      note: rows.join(" and "),
    };
  };
  return [
    figure(value === null ? "Weight now" : "Buying power now", now),
    night === null
      ? { label: "Tonight", value: "not available", note: "not covered" }
      : figure("Tonight", ["EXTENDED", night]),
    figure("This weekend", ["WEEKEND"]),
  ];
}

function Figures({ figures }: { readonly figures: readonly Figure[] }): ReactNode {
  return (
    <dl className="power">
      {figures.map((figure) => (
        <div key={figure.label}>
          <dt>{figure.label}</dt>
          <dd>{figure.value}</dd>
          <dd className="muted">{figure.note}</dd>
        </div>
      ))}
    </dl>
  );
}

function Power({
  source,
  state,
  night,
  account,
  accountNote,
}: {
  readonly source: Ready;
  readonly state: SessionState;
  readonly night: Session | null;
  readonly account: AccountClock | null;
  readonly accountNote: string;
}): ReactNode {
  const [mint, setMint] = useState(source.assets[0]?.mint ?? "");
  const [amount, setAmount] = useState("");
  if (account !== null) {
    return (
      <section aria-label="Your buying power">
        <p className="chip">Your margin account, valued on chain</p>
        <Figures figures={accountFigures(account, night)} />
        <p className="muted">
          What you can still borrow: initial credit plus hedge equity, minus debt. A negative figure
          means no new borrowing.
        </p>
      </section>
    );
  }
  const asset = source.assets.find((candidate) => candidate.mint === mint);
  if (asset === undefined) {
    return <p className="error">No collateral asset is listed: buying power is not available.</p>;
  }
  const value = parseUsdc(amount);
  return (
    <section aria-label="Simulated buying power">
      <p className="chip">Simulation, not your account</p>
      <div className="row inputs">
        <label>
          Token{" "}
          <select
            value={mint}
            onChange={(event) => {
              setMint(event.target.value);
            }}
          >
            {source.assets.map((candidate) => (
              <option key={candidate.mint} value={candidate.mint}>
                {candidate.token}
              </option>
            ))}
          </select>
        </label>
        <label>
          Position value in USD{" "}
          <input
            value={amount}
            inputMode="decimal"
            onChange={(event) => {
              setAmount(event.target.value);
            }}
          />
        </label>
      </div>
      <Figures figures={simulatedFigures(asset, value === 0n ? null : value, state, night)} />
      <p className="muted">
        Simulated from the {asset.source === "chain" ? "on-chain" : "calibrated"} initial weights,
        before any debt, hedge relief or earnings overlay. {accountNote}
      </p>
    </section>
  );
}

function Freeze({ flags }: { readonly flags: number }): ReactNode {
  if ((flags & COLLATERAL_FLAGS.BORROWING_FROZEN) === 0) return null;
  return (
    <p className="error">
      {(flags & COLLATERAL_FLAGS.TWO_CLOCK_DISAGREEMENT) !== 0
        ? "The two clocks disagree (calendar and Phoenix price regime): the more conservative weights apply. "
        : ""}
      Borrowing is frozen for this account right now.
    </p>
  );
}

const subscribeNever = (): (() => void) => () => undefined;

export function ClockBoard({
  source,
  serverNow,
}: {
  readonly source: Ready;
  readonly serverNow: number;
}): ReactNode {
  const [now, setNow] = useState(serverNow);
  useEffect(() => {
    const timer = setInterval(() => {
      setNow(Math.floor(Date.now() / 1000));
    }, 1000);
    return () => {
      clearInterval(timer);
    };
  }, []);
  const state = sessionState(source.calendar, now);
  const session = state?.session;
  useEffect(() => {
    document.documentElement.dataset["theme"] = themeFor(session);
  }, [session]);

  // The visitor's time zone is only known in the browser.
  const inBrowser = useSyncExternalStore(
    subscribeNever,
    () => true,
    () => false,
  );

  // Read again at each boundary.
  const boundary = state?.nextBoundary;
  const read = useOwnerRead(useCallback((owner) => fetchAccountClock(owner), [boundary]));
  const account = read.status === "done" ? read.value : null;
  const accountNote = {
    "no-wallet": "Connect a wallet to see your own account.",
    loading: "Reading your account…",
    error: read.status === "error" ? `Your account is not available: ${read.message}` : "",
    done: "This wallet has no margin account here.",
  }[read.status];

  if (state === null) {
    return (
      <>
        <h1>Session not available</h1>
        <p className="error">
          The calendar does not cover this instant, so no session is assumed. Borrowing is frozen.
        </p>
      </>
    );
  }
  const copy = SESSION_COPY[state.session];
  return (
    <>
      <div className="session">
        <div>
          <p className="chip lamp">
            Session now: <strong>{state.session}</strong>
            {state.pre && ` · PRE ${state.nextSession}`}
          </p>
          <h1>{copy.title}</h1>
          <p>{copy.detail}</p>
        </div>
        <div className="countdown">
          <p className="muted">{state.nextSession} starts in</p>
          <p className="countdown-figure figures">{formatCountdown(state.nextBoundary - now)}</p>
          <p className="muted figures">
            {formatNewYork(state.nextBoundary)}
            {inBrowser &&
              ` (${new Date(state.nextBoundary * 1000).toLocaleString("en-GB", { weekday: "short", hour: "2-digit", minute: "2-digit" })} your time)`}
          </p>
        </div>
      </div>
      {account !== null && <Freeze flags={account.NOW.flags} />}
      <Power
        source={source}
        state={state}
        night={nightSession(source.calendar, now)}
        account={account}
        accountNote={accountNote}
      />
      <section>
        <h2>The week ahead</h2>
        <WeekStrip calendar={source.calendar} now={now} />
      </section>
      <section>
        <Ahead calendar={source.calendar} assets={source.assets} now={now} account={account} />
      </section>
      <section>
        <h2>Where these figures come from</h2>
        <ul>
          <li>
            Calendar:{" "}
            {source.calendarSource === "chain"
              ? "the pool's calendar account."
              : "tests/fixtures/calendar/nyse-2026-12_2027-12.json in the repository."}
          </li>
          <li>
            Weights:{" "}
            {source.poolDeployed
              ? "the Asset accounts on chain."
              : "risk/out/risk-params.json, method in docs/risk-calibration.md."}
          </li>
          {!source.poolDeployed && (
            <li>
              The program is not deployed on this cluster yet: no account is live, and nothing here
              is a position.
            </li>
          )}
          <li>
            The countdown follows the exit calendar. Phoenix&apos;s own price regime is checked when
            an account is valued, and is not read without one.
          </li>
        </ul>
      </section>
    </>
  );
}
