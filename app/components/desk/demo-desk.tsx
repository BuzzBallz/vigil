"use client";

import { sessionState } from "@vigil/client";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";

import { explainFailure } from "../../lib/activity.ts";
import type { CashAction } from "../../lib/borrow-actions.ts";
import type { ClockSource } from "../../lib/clock.ts";
import { applyDemo, startingBook } from "../../lib/demo.ts";
import type { DemoAction } from "../../lib/demo.ts";
import { demoGates } from "../../lib/desk-gates.ts";
import { accountEquity, demoDesk, exposures, tokenWeights } from "../../lib/desk-view.ts";
import { fetchMarkets } from "../../lib/desk.ts";
import type { DeskListing } from "../../lib/desk.ts";
import { marketMaxLeverage } from "../../lib/leverage.ts";
import { useDemoBook } from "../demo/demo-book.tsx";
import { useLive } from "../use-live.ts";
import { useNow } from "../use-now.ts";
import { AccountStrip } from "./account-strip.tsx";
import { ActivityList } from "./activity-list.tsx";
import { DeskBar } from "./desk-bar.tsx";
import { DeskLayout } from "./desk-layout.tsx";
import { Positions } from "./positions.tsx";
import { Ticket } from "./ticket.tsx";
import type { TicketActions } from "./ticket.tsx";
import { useActivity } from "./use-activity.ts";

type Ready = Extract<ClockSource, { status: "ok" }>;

const MARKS_EVERY_MS = 6_000;

const CASH: Readonly<Record<CashAction, { readonly step: string; readonly kind: DemoKind }>> = {
  borrow: { step: "Borrow", kind: "borrowTrade" },
  repayWallet: { step: "Repay from the wallet", kind: "repay" },
  repayTrade: { step: "Repay from the trading account", kind: "repayTrade" },
  withdraw: { step: "Withdraw to the wallet", kind: "withdrawTrade" },
};
type DemoKind = "borrowTrade" | "repay" | "repayTrade" | "withdrawTrade";

const nothing = (): Promise<void> => Promise.resolve();

/**
 * The Borrow terminal over the fictional book: nothing is signed or sent. The session, the weights
 * and the Phoenix marks are the real ones, read from chain; the book itself is invented and says so.
 */
export function DemoDesk({
  source,
  listing,
  serverNow,
}: {
  readonly source: Ready;
  /** Null: the pool or its assets could not be read, so there is no mark to trade at. */
  readonly listing: DeskListing | null;
  readonly serverNow: number;
}): ReactNode {
  const now = useNow(serverNow);
  const first = source.assets[0]?.mint ?? "";
  const [book, setBook] = useDemoBook(startingBook(first));
  const latest = useRef(book);
  useEffect(() => {
    latest.current = book;
  });
  const state = sessionState(source.calendar, now);

  // A market for each listed token of the demo that has one on chain.
  const listed = source.assets.flatMap((asset) => {
    const found = listing?.markets.find((market) => market.mint === asset.mint);
    return found === undefined ? [] : [found];
  });
  const perpAssetMap = listing?.perpAssetMap ?? null;
  const indexes = listed.map((market) => market.perpAssetIndex);
  const marks = useLive(
    perpAssetMap === null ? null : `${perpAssetMap}:${indexes.join(",")}`,
    () =>
      perpAssetMap === null
        ? Promise.reject(new Error("the pool was not read: there is no market to read"))
        : fetchMarkets(perpAssetMap, indexes),
    MARKS_EVERY_MS,
  );
  const { refresh: refreshMarks } = marks;
  const markets = marks.value;

  // The book is invented, the marks are not: after an order or on Refresh they are read again, and
  // what depends on them is marked as updating until the new ones are on screen.
  const [updating, setUpdating] = useState(false);
  const readAgain = useCallback(async (): Promise<void> => {
    setUpdating(true);
    try {
      await refreshMarks();
    } finally {
      setUpdating(false);
    }
  }, [refreshMarks]);

  const activity = useActivity(nothing);
  const [selected, setSelected] = useState<number | null>(null);
  const marketIndex = selected ?? listed[0]?.perpAssetIndex ?? null;

  const view = state === null ? null : demoDesk(book, source.assets, state, markets ?? {});
  const perps = view?.perps ?? [];
  // The fictional trading account: its cash plus the PnL of its positions at the live marks.
  const tradingEquity = accountEquity(book.tradeCash, perps, "trading", null);
  const tokenOf = (mint: string): string =>
    source.assets.find((asset) => asset.mint === mint)?.token ?? "token";

  const act = (step: string, detail: string, action: DemoAction): boolean => {
    const result = applyDemo(latest.current, action, source.assets, state);
    if (result.ok) {
      latest.current = result.book;
      setBook(result.book);
    }
    activity.record({ step, detail }, result);
    return result.ok;
  };

  const actions: TicketActions = {
    deposit: (mint, amount) =>
      Promise.resolve(
        act("Deposit", `$${amount} of ${tokenOf(mint)}`, { kind: "deposit", mint, amount }),
      ),
    cash: (action, amount) =>
      Promise.resolve(
        act(CASH[action].step, `${amount} USDC`, { kind: CASH[action].kind, amount }),
      ),
    order: async (index, order) => {
      const step = `${order.side === "buy" ? "Buy" : "Sell"}${order.reduceOnly ? ", reduce only" : ""}`;
      const name = markets?.[index]?.symbol ?? "perp";
      if (perpAssetMap === null) {
        activity.record(
          { step, detail: `${order.size} ${name}` },
          { ok: false, message: "No Phoenix market could be read." },
        );
        return false;
      }
      try {
        // Filled at the mark read now, as an order would be priced: not at the one on screen.
        const market = (await fetchMarkets(perpAssetMap, [index]))[index] ?? null;
        if (market === null) {
          throw new Error("this market could not be read on Phoenix");
        }
        const done = act(step, `${order.size} ${market.symbol}`, {
          kind: "order",
          market: {
            index,
            symbol: market.symbol,
            markTicks: market.markTicks,
            tickSize: market.tickSize,
            baseLotDecimals: market.baseLotDecimals,
            leverageTiers: market.leverageTiers,
          },
          side: order.side,
          size: order.size,
          reduceOnly: order.reduceOnly,
        });
        void readAgain();
        return done;
      } catch (error: unknown) {
        activity.record(
          { step, detail: `${order.size} ${name}` },
          { ok: false, message: explainFailure(error) },
        );
        return false;
      }
    },
    sell: () => Promise.resolve(false),
  };

  return (
    <DeskLayout
      serious={view !== null && view.strip.debt > 0n && !view.strip.healthy}
      banner={
        <>
          <p className="chip lamp">Demo account, fictional: nothing is signed or sent</p>
          <p className="desk-banner-note">
            The session, the weights and the Phoenix mark are read from chain. The book is invented.
          </p>
          <button
            type="button"
            className="link"
            onClick={() => {
              setBook(null);
            }}
          >
            Reset the demo
          </button>
        </>
      }
      bar={
        <DeskBar
          markets={listed.map((market) => {
            const weights = source.assets.find((asset) => asset.mint === market.mint)?.weights;
            const pair =
              weights === undefined || state === null ? null : tokenWeights(weights, state);
            return {
              index: market.perpAssetIndex,
              token: market.token,
              market: markets?.[market.perpAssetIndex],
              weightNowBps: pair?.nowBps ?? null,
              weightNextBps: pair?.nextBps ?? null,
            };
          })}
          selected={marketIndex}
          onSelect={setSelected}
          state={state}
          silent="No session: the calendar is silent"
          now={now}
          read={{
            at: marks.readAt,
            refreshing: marks.refreshing,
            updating,
            error: marks.error,
            onRefresh: () => {
              void readAgain();
            },
          }}
        />
      }
      account={
        <AccountStrip
          phase={view === null ? "no-session" : "ready"}
          strip={view?.strip ?? null}
          tradingCash={book.tradeCash}
          tradeMargin={null}
          readAt={null}
          updating={false}
          demo
        />
      }
      positions={
        <Positions
          loadingPerps={false}
          loadingCollateral={false}
          updating={updating}
          perps={perps}
          equity={{ trading: tradingEquity, hedge: null }}
          marketMax={
            marketIndex === null
              ? null
              : marketMaxLeverage(markets?.[marketIndex]?.leverageTiers ?? null)
          }
          collateral={view?.collateral ?? []}
          nextSession={state?.nextSession ?? null}
          emptyPerps={
            book.tradeCash > 0n
              ? "No open position. Buy or sell in the Trade tab: the demo fills at the live Phoenix mark."
              : "No open position. Borrow USDC into the trading account in the Cash tab, then buy or sell in the Trade tab."
          }
          emptyCollateral="Nothing deposited. Deposit a stock token in the Deposit tab: it becomes your borrow limit."
          hedgeNote={null}
          demo
        />
      }
      activity={
        <ActivityList
          entries={activity.entries}
          empty="Nothing done yet in this demo. Each step of the ticket lands here with what the program would answer; no transaction exists."
        />
      }
      ticket={
        <Ticket
          blocked={null}
          busy={false}
          setup={[]}
          collaterals={source.assets.map((asset) => ({
            mint: asset.mint,
            token: asset.token,
            decimals: 6,
            unit: "USD",
            wallet: null,
            held: book.collateral[asset.mint] ?? 0n,
          }))}
          markets={listed.map((market) => ({
            index: market.perpAssetIndex,
            token: market.token,
            market: markets?.[market.perpAssetIndex],
            baseLots: book.perps[market.perpAssetIndex]?.baseLots ?? 0n,
          }))}
          marketIndex={marketIndex}
          onMarket={setSelected}
          figures={{
            walletUsdc: book.wallet,
            tradingCash: book.tradeCash,
            debt: book.debt,
            available: view?.strip.available ?? null,
          }}
          trading={{ equity: tradingEquity, positions: exposures(perps, "trading") }}
          reasons={demoGates(book, state, listed.length > 0)}
          actions={actions}
          demo
        />
      }
    />
  );
}
