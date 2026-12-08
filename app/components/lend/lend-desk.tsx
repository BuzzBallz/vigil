"use client";

import { atomsForRedeem, lendInstruction, redeemInstruction, sharesForLend } from "@vigil/client";
import { useCallback, useEffect, useState } from "react";
import type { ReactNode } from "react";

import { amountProblem, decimalText, readAmount } from "../../lib/amount.ts";
import { formatBps, formatTimeOfDay, formatUsdExact, formatUsdc } from "../../lib/format.ts";
import { fetchLendDesk, lendGates } from "../../lib/lend-desk.ts";
import type { PoolFigures } from "../../lib/lend-desk.ts";
import { ActivityList } from "../desk/activity-list.tsx";
import { Amount, Reason, Row, plainAmount } from "../desk/fields.tsx";
import { useActivity } from "../desk/use-activity.ts";
import { useLive } from "../use-live.ts";
import { useConnection, useOwner } from "../wallet.tsx";

const EVERY_MS = 30_000;
const TABS = ["Lend", "Redeem"] as const;
type Tab = (typeof TABS)[number];

const skeleton = (width: string): ReactNode => (
  <span className="skeleton" style={{ width }} aria-hidden="true" />
);

/**
 * The pool's figures and the wallet's position, read from chain and read again after each step:
 * the figures stay on screen while they are read, and change in place.
 */
export function LendDesk({
  initial,
  children,
}: {
  /** The pool as the server read it for this request. Null: it could not be read, or there is none. */
  readonly initial: PoolFigures | null;
  /** What the page says beside the ticket: it sits between the position and the activity. */
  readonly children?: ReactNode;
}): ReactNode {
  const connection = useConnection();
  const owner = useOwner();
  const read = useLive(owner ?? "nobody", () => fetchLendDesk(owner), EVERY_MS);
  const { refresh } = read;

  // The pool's figures do not belong to a wallet: connecting one does not blank them.
  const [figures, setFigures] = useState(initial);
  useEffect(() => {
    if (read.value != null) {
      setFigures(read.value.figures);
    }
  }, [read.value]);

  const [updating, setUpdating] = useState(false);
  const readAgain = useCallback(async (): Promise<void> => {
    setUpdating(true);
    try {
      await refresh();
    } finally {
      setUpdating(false);
    }
  }, [refresh]);
  const activity = useActivity(readAgain);

  const [tab, setTab] = useState<Tab>("Lend");
  const [amount, setAmount] = useState("");
  const [shares, setShares] = useState("");

  const state = read.value ?? null;
  const lender = state?.lender ?? null;
  const loading = read.value === undefined && read.error === null;
  const gates = state === null ? null : lendGates(state);
  const blocked =
    owner === null || connection === null
      ? "Connect a wallet to lend or redeem."
      : read.value === undefined
        ? read.error === null
          ? "Your position is being read."
          : `The chain could not be read, so nothing can be sent. ${read.error}`
        : read.value === null
          ? "There is no pool at this address: nothing to lend into."
          : null;
  const waiting = activity.busy ? "A step is on its way: one at a time." : null;

  const atoms = readAmount(amount, 6);
  const shareCount = /^\d+$/.test(shares) ? BigInt(shares) : null;
  const lendReason =
    blocked ??
    gates?.lend ??
    amountProblem(amount, "USDC", 6) ??
    (lender?.walletUsdc != null && atoms !== null && atoms > lender.walletUsdc
      ? `Your wallet holds ${formatUsdExact(lender.walletUsdc)}.`
      : null) ??
    (state !== null && atoms !== null && atoms > state.figures.headroom
      ? `The cap leaves room for ${formatUsdExact(state.figures.headroom)}.`
      : null) ??
    waiting;
  const redeemReason =
    blocked ??
    gates?.redeem ??
    (shares !== "" && shareCount === null ? "A number of shares is a whole number." : null) ??
    (lender !== null && shareCount !== null && shareCount > lender.shares
      ? `You hold ${lender.shares.toLocaleString("en-US")} shares.`
      : null) ??
    (state !== null &&
    shareCount !== null &&
    atomsForRedeem(state.pool.ledger, shareCount) > state.figures.cash
      ? `The pool holds ${formatUsdExact(state.figures.cash)} now: the rest is lent out.`
      : null) ??
    waiting;
  const lendMax =
    lender?.walletUsdc == null || state === null
      ? null
      : lender.walletUsdc < state.figures.headroom
        ? lender.walletUsdc
        : state.figures.headroom;

  const poolCell = (
    label: string,
    value: (pool: PoolFigures) => string,
    note: string,
  ): ReactNode => (
    <div className="desk-cell">
      <dt>{label}</dt>
      <dd className="desk-value">
        {figures === null ? (loading ? skeleton("6ch") : "—") : value(figures)}
      </dd>
      <dd className="desk-note">
        {figures === null && !loading ? "the pool could not be read" : note}
      </dd>
    </div>
  );
  const mine = (label: string, value: string | null, note: string): ReactNode => (
    <div className="desk-cell">
      <dt>{label}</dt>
      <dd className="desk-value">
        {owner === null ? "—" : (value ?? (loading ? skeleton("6ch") : "—"))}
      </dd>
      <dd className="desk-note">{owner === null ? "connect a wallet" : note}</dd>
    </div>
  );

  return (
    <>
      <section className="lend-pool" aria-label="Pool now">
        <div className="desk-head">
          <h2 className="t-title">Pool now</h2>
          <p className="desk-stamp">
            <span className="figures" role="status">
              {read.readAt === null
                ? read.error === null
                  ? "Reading the chain"
                  : "Chain not read"
                : `${read.error !== null ? "Not read since" : updating ? "Updating, last read" : "Read"} ${formatTimeOfDay(read.readAt)}`}
            </span>{" "}
            <button
              type="button"
              className="desk-refresh"
              title={read.error ?? "Read the chain again"}
              onClick={() => {
                void readAgain();
              }}
            >
              Refresh
            </button>
          </p>
        </div>
        <dl
          className="desk-strip lend-strip"
          aria-busy={updating}
          data-updating={updating || undefined}
        >
          {poolCell(
            "USDC in the pool",
            (pool) => formatUsdExact(pool.cash),
            "available to redeem or borrow",
          )}
          {poolCell(
            "Room under the cap",
            (pool) => formatUsdExact(pool.headroom),
            "cap minus what lenders are owed, reserve included",
          )}
          {poolCell(
            "Utilisation",
            (pool) => formatBps(pool.utilisationBps),
            "debt over cash plus debt",
          )}
          {poolCell(
            "Borrow rate",
            (pool) => formatBps(pool.borrowRateBps),
            "per year, paid by borrowers",
          )}
        </dl>
        {figures !== null && (
          <p className="desk-foot">
            Lending cap {formatUsdExact(figures.cap)}. Allowlist {figures.guarded ? "on" : "off"}.
            Deposits {figures.depositsPaused ? "paused" : "open"}. Utilisation and rate date from
            the pool&apos;s last interest update.
          </p>
        )}
      </section>

      <section className="lend-ticket" aria-label="Your position">
        <div className="desk-head">
          <h2 className="t-title">Your position</h2>
        </div>
        <dl
          className="desk-strip lend-strip"
          aria-busy={updating}
          data-updating={updating || undefined}
        >
          {mine(
            "Worth now",
            lender === null ? null : formatUsdExact(lender.worth),
            "USDC your shares redeem for",
          )}
          {mine(
            "USDC in your wallet",
            lender === null
              ? null
              : lender.walletUsdc === null
                ? "—"
                : formatUsdExact(lender.walletUsdc),
            lender !== null && lender.walletUsdc === null ? "no USDC token account" : "to lend",
          )}
        </dl>
        <div className="tabs desk-tabs">
          <div role="tablist" aria-label="Step">
            {TABS.map((name) => (
              <button
                key={name}
                type="button"
                role="tab"
                aria-selected={tab === name}
                onClick={() => {
                  setTab(name);
                }}
              >
                {name}
              </button>
            ))}
          </div>
          <div role="tabpanel" className="desk-form">
            {tab === "Lend" ? (
              <form
                onSubmit={(event) => {
                  event.preventDefault();
                  if (
                    lendReason !== null ||
                    atoms === null ||
                    atoms === 0n ||
                    lender === null ||
                    connection === null
                  ) {
                    return;
                  }
                  void activity
                    .send(
                      { step: "Lend", detail: `${decimalText(amount) ?? amount} USDC` },
                      connection,
                      lender.accounts.lender,
                      () =>
                        Promise.resolve({
                          instructions: [lendInstruction(lender.accounts, atoms)],
                        }),
                    )
                    .then((done) => {
                      // A form left filled reads as an order still to send, next to figures that already moved.
                      if (done) setAmount("");
                    });
                }}
              >
                <Amount
                  label="Amount"
                  unit="USDC"
                  value={amount}
                  onChange={setAmount}
                  disabled={blocked !== null}
                  onMax={
                    lendMax === null
                      ? undefined
                      : () => {
                          setAmount(plainAmount(lendMax, 6));
                        }
                  }
                />
                <dl className="rows">
                  <Row
                    label="You would receive"
                    value={
                      state === null || atoms === null || atoms === 0n
                        ? "—"
                        : `${sharesForLend(state.pool.ledger, atoms).toLocaleString("en-US")} shares`
                    }
                  />
                  <Row
                    label="Your shares"
                    value={lender === null ? "—" : lender.shares.toLocaleString("en-US")}
                  />
                </dl>
                <button
                  type="submit"
                  className="desk-submit"
                  disabled={lendReason !== null || atoms === null || atoms === 0n}
                >
                  Lend USDC
                </button>
                <Reason text={lendReason} />
              </form>
            ) : (
              <form
                onSubmit={(event) => {
                  event.preventDefault();
                  if (
                    redeemReason !== null ||
                    shareCount === null ||
                    shareCount === 0n ||
                    lender === null ||
                    connection === null
                  ) {
                    return;
                  }
                  void activity
                    .send(
                      {
                        step: "Redeem",
                        detail: `${shareCount.toLocaleString("en-US")} shares`,
                      },
                      connection,
                      lender.accounts.lender,
                      () =>
                        Promise.resolve({
                          instructions: [redeemInstruction(lender.accounts, shareCount)],
                        }),
                    )
                    .then((done) => {
                      if (done) setShares("");
                    });
                }}
              >
                <Amount
                  label="Shares"
                  unit="shares"
                  value={shares}
                  onChange={setShares}
                  disabled={blocked !== null}
                  onMax={
                    lender === null || lender.shares === 0n
                      ? undefined
                      : () => {
                          setShares(lender.shares.toString());
                        }
                  }
                />
                <dl className="rows">
                  <Row
                    label="You would receive"
                    value={
                      state === null || shareCount === null || shareCount === 0n
                        ? "—"
                        : `${formatUsdc(atomsForRedeem(state.pool.ledger, shareCount))} USDC`
                    }
                  />
                  <Row
                    label="Your shares"
                    value={lender === null ? "—" : lender.shares.toLocaleString("en-US")}
                  />
                </dl>
                <button
                  type="submit"
                  className="desk-submit"
                  disabled={redeemReason !== null || shareCount === null || shareCount === 0n}
                >
                  Redeem shares
                </button>
                <Reason text={redeemReason} />
              </form>
            )}
          </div>
        </div>
      </section>

      {children}

      <section className="lend-activity" aria-label="Activity">
        <ActivityList
          entries={activity.entries}
          empty="No transaction yet in this browser session. A lend or a redeem lands here with its state and a link to the explorer."
        />
      </section>
    </>
  );
}
