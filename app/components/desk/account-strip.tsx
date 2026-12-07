import type { CSSProperties, ReactNode } from "react";

import type { StripView } from "../../lib/desk-view.ts";
import { formatBps, formatTimeOfDay, formatUsdExact } from "../../lib/format.ts";
import type { TraderMargin } from "../../lib/phoenix-trader.ts";
import { SESSION_COPY } from "../clock/session-copy.ts";

/** What the strip can say when it has no figure to show. */
export type StripPhase =
  "no-wallet" | "first-load" | "unavailable" | "no-pool" | "no-session" | "no-account" | "ready";

interface Cell {
  readonly label: string;
  readonly value: ReactNode;
  readonly note: ReactNode;
  readonly tone?: "warn";
}

const ABSENT = "—";
const LABELS = ["Collateral", "Weight", "Borrow limit", "Debt", "Health", "Trading cash"] as const;

const WHY: Readonly<Record<Exclude<StripPhase, "ready" | "first-load">, string>> = {
  "no-wallet": "connect a wallet",
  unavailable: "the chain could not be read",
  "no-pool": "no pool at this address",
  "no-session": "the calendar is silent",
  "no-account": "no margin account yet",
};

/** The account in one line: always on screen, whatever the ticket shows. */
export function AccountStrip({
  phase,
  strip,
  tradingCash,
  tradeMargin,
  readAt,
  updating,
  demo,
}: {
  readonly phase: StripPhase;
  /** Null unless `phase` is "ready". */
  readonly strip: StripView | null;
  /** Micro-USD in the Phoenix trading account. Null: no trading account. Undefined: not read yet. */
  readonly tradingCash: bigint | null | undefined;
  /** Phoenix's own margin view of the trading account, when it was read. */
  readonly tradeMargin: TraderMargin | null;
  /** When the figures were read, in milliseconds. Null: nothing read. */
  readonly readAt: number | null;
  /** The figures are being read again after a step: they stay, marked. */
  readonly updating: boolean;
  readonly demo: boolean;
}): ReactNode {
  const skeleton = (width: string): ReactNode => (
    <span className="skeleton" style={{ width }} aria-hidden="true" />
  );
  const absent = (label: string): Cell => ({
    label,
    value: phase === "first-load" ? skeleton("6ch") : ABSENT,
    note: phase === "first-load" ? skeleton("12ch") : phase === "ready" ? "" : WHY[phase],
  });
  const next = strip?.nextSession == null ? null : SESSION_COPY[strip.nextSession].name;
  const cash: Cell = {
    label: "Trading cash",
    value:
      tradingCash === undefined
        ? skeleton("6ch")
        : tradingCash === null
          ? ABSENT
          : formatUsdExact(tradingCash),
    note:
      tradingCash === undefined ? (
        skeleton("12ch")
      ) : tradingCash === null ? (
        "no Phoenix trading account"
      ) : tradeMargin !== null && tradeMargin.positionCount > 0 ? (
        <>
          <span className="figures">{formatUsdExact(tradeMargin.withdrawable)}</span> withdrawable
          on Phoenix
        </>
      ) : demo ? (
        "USDC, fictional trading account"
      ) : (
        "USDC in the Phoenix trading account"
      ),
  };
  const cells: Cell[] =
    strip === null
      ? LABELS.map(absent)
      : [
          {
            label: "Collateral",
            value: formatUsdExact(strip.collateralValue),
            note: demo ? "held as a value in the demo" : "as the program values it",
          },
          {
            label: "Weight",
            value:
              strip.weightNowBps === null ? (
                ABSENT
              ) : (
                <>
                  {formatBps(strip.weightNowBps)}
                  {strip.weightNextBps !== null && strip.weightNextBps !== strip.weightNowBps && (
                    <span className="desk-then"> → {formatBps(strip.weightNextBps)}</span>
                  )}
                </>
              ),
            note:
              strip.weightNowBps === null
                ? "no collateral to weigh"
                : next === null || strip.weightNextBps === null
                  ? "of the value counts now"
                  : strip.weightNextBps === strip.weightNowBps
                    ? `now, the same in ${next.toLowerCase()}`
                    : `now, then in ${next.toLowerCase()}`,
          },
          {
            label: "Borrow limit",
            value: formatUsdExact(strip.borrowLimit),
            note: (
              <>
                <span className="figures">{formatUsdExact(strip.available)}</span> left
                {strip.borrowLimitNext !== null && next !== null && (
                  <>
                    , <span className="figures">{formatUsdExact(strip.borrowLimitNext)}</span> in{" "}
                    {next.toLowerCase()}
                  </>
                )}
              </>
            ),
          },
          {
            label: "Debt",
            value: formatUsdExact(strip.debt),
            note: demo ? "USDC owed to the demo pool" : "USDC owed to the pool",
          },
          {
            label: "Health",
            value:
              strip.debt === 0n ? (
                "No debt"
              ) : (
                <>
                  {Math.round(strip.healthLevel * 100)}%
                  <span
                    className="gauge desk-gauge"
                    aria-hidden="true"
                    style={
                      {
                        "--level": strip.healthLevel,
                        "--from": strip.healthLevel,
                      } as CSSProperties
                    }
                  >
                    <span className="gauge-fill" />
                  </span>
                </>
              ),
            note:
              strip.debt === 0n ? (
                "nothing to cover"
              ) : strip.healthy ? (
                <>
                  <span className="figures">{formatUsdExact(strip.healthMargin)}</span> above
                  maintenance
                </>
              ) : (
                <>
                  <span className="figures">{formatUsdExact(-strip.healthMargin)}</span> under
                  maintenance: can be de-risked
                </>
              ),
            ...(strip.debt > 0n && !strip.healthy ? { tone: "warn" as const } : {}),
          },
          cash,
        ];
  return (
    <>
      <div className="desk-head">
        <h2 className="t-title">Account</h2>
        <p className="desk-stamp figures">
          {readAt === null
            ? phase === "first-load"
              ? "Reading the chain"
              : ""
            : `${updating ? "Updating, last read" : "Read"} ${formatTimeOfDay(readAt)}`}
        </p>
      </div>
      <dl className="desk-strip" aria-busy={updating} data-updating={updating || undefined}>
        {cells.map((cell) => (
          <div key={cell.label} className="desk-cell" data-tone={cell.tone}>
            <dt>{cell.label}</dt>
            <dd className="desk-value">{cell.value}</dd>
            <dd className="desk-note">{cell.note}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}
