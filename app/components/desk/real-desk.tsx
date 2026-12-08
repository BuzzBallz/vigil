"use client";

import type { Address } from "@solana/kit";
import {
  MAINNET_USDC_MINT,
  PROGRAM_ID,
  deriveAddresses,
  microUsdPerShare,
  parseTokenAmount,
  parseUsdc,
  sessionState,
} from "@vigil/client";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";

import {
  cashInstructions,
  depositInstructions,
  linkPhoenixInstructions,
  openAccountInstructions,
  orderInstructions,
} from "../../lib/borrow-actions.ts";
import type { CashAction } from "../../lib/borrow-actions.ts";
import { deskGates } from "../../lib/desk-gates.ts";
import {
  accountEquity,
  accountStrip,
  collateralRows,
  exposures,
  perpRows,
  tokenWeights,
} from "../../lib/desk-view.ts";
import { fetchDeskAccount, fetchDeskLive, fetchMarkets, listedMarket } from "../../lib/desk.ts";
import type { DeskLive, ListedMarket } from "../../lib/desk.ts";
import { formatUsd, shortAddress } from "../../lib/format.ts";
import { marketMaxLeverage } from "../../lib/leverage.ts";
import { prepareSale } from "../../lib/sell-to-repay.ts";
import { fetchPerpMarket } from "../../lib/trade.ts";
import { useLive } from "../use-live.ts";
import { useNow } from "../use-now.ts";
import { useConnection, useOwner } from "../wallet.tsx";
import { AccountStrip } from "./account-strip.tsx";
import type { StripPhase } from "./account-strip.tsx";
import { ActivityList } from "./activity-list.tsx";
import { DeskBar } from "./desk-bar.tsx";
import { DeskLayout } from "./desk-layout.tsx";
import type { DeskSource } from "./desk-layout.tsx";
import { Positions } from "./positions.tsx";
import { Ticket } from "./ticket.tsx";
import type { SetupStep, TicketActions } from "./ticket.tsx";
import { useActivity } from "./use-activity.ts";

/** The account's structure and the program's views: on load, after each step, and this often. */
const ACCOUNT_EVERY_MS = 30_000;
/** The Phoenix trader accounts and the marks. */
const LIVE_EVERY_MS = 6_000;

const CASH_STEP: Readonly<Record<CashAction, string>> = {
  borrow: "Borrow",
  repayWallet: "Repay from the wallet",
  repayTrade: "Repay from the trading account",
  withdraw: "Withdraw to the wallet",
};

/** The Phoenix accounts and marks, with the wallet they were read for. */
interface LiveSnapshot {
  readonly owner: Address | null;
  readonly live: DeskLive;
}

/** The Borrow terminal over the real accounts. Nothing here is signed without the wallet. */
export function RealDesk({
  mints,
  source,
  serverNow,
}: {
  /** Mints of the listed assets (from the calibration): the ones on chain are offered. */
  readonly mints: readonly string[];
  readonly source: DeskSource;
  readonly serverNow: number;
}): ReactNode {
  const connection = useConnection();
  const owner = useOwner();
  const now = useNow(serverNow);
  const state = source.calendar === null ? null : sessionState(source.calendar, now);

  const account = useLive(
    owner,
    () =>
      owner === null
        ? Promise.reject(new Error("no wallet is connected"))
        : fetchDeskAccount(owner, mints),
    ACCOUNT_EVERY_MS,
  );
  const desk = account.value ?? null;

  const listed: readonly ListedMarket[] =
    desk?.borrower.collaterals.map((collateral) => listedMarket(collateral.asset)) ??
    source.listing?.markets ??
    [];
  const perpAssetMap = desk?.borrower.pool.perpAssetMap ?? source.listing?.perpAssetMap ?? null;
  const indexes = listed.map((market) => market.perpAssetIndex);
  // The marks are read for the map and the markets, whoever is connected: a wallet arriving
  // does not blank them.
  const live = useLive<LiveSnapshot>(
    perpAssetMap === null ? null : `${perpAssetMap}:${indexes.join(",")}`,
    async () => {
      if (perpAssetMap === null) {
        throw new Error("the pool was not read: there is no market to read");
      }
      if (owner === null) {
        const markets = await fetchMarkets(perpAssetMap, indexes);
        return { owner, live: { trade: null, hedge: null, markets, readAt: Date.now() } };
      }
      const derived = await deriveAddresses(PROGRAM_ID as Address, MAINNET_USDC_MINT, owner);
      const traders = {
        trade: derived.tradeTrader.address,
        hedge: derived.hedgeTrader.address,
      };
      return { owner, live: await fetchDeskLive(perpAssetMap, traders, indexes) };
    },
    LIVE_EVERY_MS,
  );

  const { refresh: refreshAccount } = account;
  const { refresh: refreshLive } = live;
  const seenOwner = useRef(owner);
  useEffect(() => {
    if (seenOwner.current !== owner) {
      seenOwner.current = owner;
      void refreshLive();
    }
  }, [owner, refreshLive]);

  const [updating, setUpdating] = useState(false);
  const readAgain = useCallback(async (): Promise<void> => {
    setUpdating(true);
    try {
      await Promise.all([refreshAccount(), refreshLive()]);
    } finally {
      setUpdating(false);
    }
  }, [refreshAccount, refreshLive]);
  const activity = useActivity(readAgain);

  const [selected, setSelected] = useState<number | null>(null);
  const marketIndex = selected ?? listed[0]?.perpAssetIndex ?? null;

  // Positions belong to a wallet: a snapshot read for another one is not shown.
  const mine = live.value?.owner === owner ? live.value.live : null;
  const markets = live.value?.live.markets;
  const perps = mine === null ? [] : perpRows(mine);
  const tradingCash = mine === null ? undefined : (mine.trade?.cash ?? null);
  const strip = desk === null ? null : accountStrip(desk);
  const collateral = desk === null ? [] : collateralRows(desk);
  const margin = desk?.borrower.margin ?? null;
  // Equity: Phoenix's own figure for the trading account when its margin view was read.
  const equity = {
    trading:
      mine?.trade == null
        ? null
        : accountEquity(mine.trade.cash, perps, "trading", desk?.tradeMargin ?? null),
    hedge: mine?.hedge == null ? null : accountEquity(mine.hedge.cash, perps, "hedge", null),
  };
  const trading =
    equity.trading === null
      ? null
      : { equity: equity.trading, positions: exposures(perps, "trading") };

  const phase: StripPhase =
    owner === null
      ? "no-wallet"
      : account.value === undefined
        ? account.error === null
          ? "first-load"
          : "unavailable"
        : account.value === null
          ? "no-pool"
          : strip === null
            ? "no-account"
            : "ready";

  const blocked =
    owner === null || connection === null
      ? "Connect a wallet to deposit, borrow or trade."
      : account.value === undefined
        ? account.error === null
          ? "Your account is being read."
          : `The chain could not be read, so nothing can be sent. ${account.error}`
        : account.value === null
          ? "There is no pool at this address: nothing to open an account in."
          : null;

  const gates =
    desk === null
      ? null
      : deskGates({
          desk,
          tradingCash: tradingCash ?? null,
          hasPosition: perps.some((row) => row.account === "trading"),
        });

  const send: typeof activity.send = activity.send;
  const run = (
    step: string,
    detail: string,
    prepare: Parameters<typeof send>[3],
  ): Promise<boolean> => {
    if (connection === null || owner === null) {
      return Promise.resolve(false);
    }
    return send({ step, detail }, connection, owner, prepare);
  };

  const actions: TicketActions = {
    deposit: (mint, amount) => {
      const chosen = desk?.borrower.collaterals.find((entry) => entry.asset.mint === mint);
      const raw = chosen === undefined ? null : parseTokenAmount(amount, chosen.asset.decimals);
      if (desk === null || chosen === undefined || raw === null || raw === 0n) {
        return Promise.resolve(false);
      }
      const token = listedMarket(chosen.asset).token;
      return run("Deposit", `${amount} ${token}`, () =>
        Promise.resolve({ instructions: depositInstructions(desk.borrower, chosen, raw) }),
      );
    },
    cash: (action, amount) => {
      const raw = parseUsdc(amount);
      if (desk === null || raw === null || raw === 0n) {
        return Promise.resolve(false);
      }
      return run(CASH_STEP[action], `${amount} USDC`, async () => ({
        instructions: await cashInstructions(desk.borrower, action, raw),
      }));
    },
    order: (index, order) => {
      const chosen = desk?.borrower.collaterals.find(
        (entry) => entry.asset.perp.perpAssetIndex === index,
      );
      if (desk === null || chosen === undefined) {
        return Promise.resolve(false);
      }
      const symbol = markets?.[index]?.symbol ?? listedMarket(chosen.asset).token;
      return run(
        `${order.side === "buy" ? "Buy" : "Sell"}${order.reduceOnly ? ", reduce only" : ""}`,
        `${order.size} ${symbol}`,
        async () => {
          // The limit is set from the mark read now, not from the one on screen.
          const market = await fetchPerpMarket(desk.borrower.pool.perpAssetMap, index);
          const built = orderInstructions(desk.borrower, chosen, market, order);
          return {
            instructions: built.instructions,
            note: `limit ${formatUsd(microUsdPerShare(market, built.limitTicks))}, mark ${formatUsd(microUsdPerShare(market, market.markTicks))}`,
          };
        },
      );
    },
    sell: (mint, amount) => {
      const chosen = desk?.borrower.collaterals.find((entry) => entry.asset.mint === mint);
      const raw = chosen === undefined ? null : parseTokenAmount(amount, chosen.asset.decimals);
      if (desk === null || chosen === undefined || raw === null || raw === 0n) {
        return Promise.resolve(false);
      }
      const token = listedMarket(chosen.asset).token;
      return run("Sell to repay", `${amount} ${token}`, async () => {
        const sale = await prepareSale(desk.borrower, chosen, raw);
        return {
          instructions: sale.instructions,
          lookupTables: sale.lookupTables,
          note: `the swap guarantees ${formatUsd(sale.minimum)}; what exceeds the debt stays in your wallet`,
        };
      });
    },
  };

  const setup: SetupStep[] =
    desk === null || gates === null || margin?.linked === true
      ? []
      : [
          {
            label: "Margin account",
            done: margin !== null,
            value: margin === null ? "" : shortAddress(desk.borrower.derived.marginAccount.address),
            action:
              margin !== null
                ? null
                : {
                    label: "Open",
                    reason: gates.setup.open,
                    run: () => {
                      void run("Open margin account", "", () =>
                        Promise.resolve({ instructions: openAccountInstructions(desk.borrower) }),
                      );
                    },
                  },
          },
          {
            label: "Phoenix trader accounts",
            done: desk.borrower.phoenixReady,
            value: desk.borrower.phoenixReady ? "registered" : "not registered yet",
            action: null,
          },
          {
            label: "Link to Phoenix",
            done: false,
            value: "",
            action: {
              label: "Link",
              reason: gates.setup.link,
              run: () => {
                void run("Link to Phoenix", "", () =>
                  Promise.resolve({ instructions: linkPhoenixInstructions(desk.borrower) }),
                );
              },
            },
          },
        ];

  const unread = "The chain could not be read. Use Refresh, in the bar above.";
  const emptyPerps =
    owner === null
      ? "Connect a wallet: the position of your Phoenix trading account shows here, with its entry price, the mark and the unrealised PnL."
      : mine === null
        ? live.error === null
          ? ""
          : `The Phoenix accounts could not be read. ${live.error}`
        : account.value === undefined
          ? account.error === null
            ? ""
            : unread
          : margin === null
            ? "No trading account yet. Open your margin account in the ticket, then link it to Phoenix."
            : !margin.linked
              ? "Your account is not linked to Phoenix yet. Link it in the ticket, then borrow and trade."
              : (tradingCash ?? 0n) > 0n
                ? "No open position. Buy or sell in the Trade tab: the position shows here with its entry, mark and PnL."
                : "No open position. Borrow USDC into the trading account in the Cash tab, then buy or sell in the Trade tab.";
  const emptyCollateral =
    owner === null
      ? "Connect a wallet to see the stock tokens you hold in escrow."
      : account.value === undefined
        ? account.error === null
          ? ""
          : unread
        : account.value === null
          ? "There is no pool at this address."
          : margin === null
            ? "Nothing in escrow. Open your margin account in the ticket, then deposit a stock token."
            : "Nothing in escrow. Deposit a stock token in the Deposit tab: it becomes your borrow limit.";
  const hedgeNote =
    mine !== null && margin?.linked === true && !perps.some((row) => row.account === "hedge")
      ? collateral.length === 0
        ? null
        : "The program holds no hedge for this account now."
      : null;

  return (
    <DeskLayout
      serious={strip !== null && strip.debt > 0n && !strip.healthy}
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
          silent={
            source.calendar === null
              ? "Clock not read: no session is assumed"
              : "No session: the calendar is silent"
          }
          now={now}
          read={{
            at: live.readAt,
            refreshing: live.refreshing || account.refreshing,
            updating,
            error: live.error ?? account.error,
            onRefresh: () => {
              void readAgain();
            },
          }}
        />
      }
      account={
        <AccountStrip
          phase={phase}
          strip={strip}
          tradingCash={strip === null ? null : tradingCash}
          tradeMargin={desk?.tradeMargin ?? null}
          readAt={account.readAt}
          updating={updating}
          demo={false}
        />
      }
      positions={
        <Positions
          loadingPerps={owner !== null && mine === null && live.error === null}
          loadingCollateral={
            owner !== null && account.value === undefined && account.error === null
          }
          updating={updating}
          perps={perps}
          equity={equity}
          marketMax={
            marketIndex === null
              ? null
              : marketMaxLeverage(markets?.[marketIndex]?.leverageTiers ?? null)
          }
          collateral={collateral}
          nextSession={strip?.nextSession ?? state?.nextSession ?? null}
          emptyPerps={emptyPerps}
          emptyCollateral={emptyCollateral}
          hedgeNote={hedgeNote}
          demo={false}
        />
      }
      activity={
        <ActivityList
          entries={activity.entries}
          empty="No transaction yet in this browser session. Each step you sign lands here with its state and a link to the explorer."
        />
      }
      ticket={
        <Ticket
          blocked={blocked}
          busy={activity.busy}
          setup={setup}
          collaterals={listed.map((market) => ({
            mint: market.mint,
            token: market.token,
            decimals: market.decimals,
            unit: market.token,
            wallet: desk === null ? null : (desk.walletTokens[market.mint] ?? null),
            held:
              desk === null
                ? null
                : (margin?.positions.find((position) => position.mint === market.mint)?.amount ??
                  0n),
          }))}
          markets={listed.map((market) => ({
            index: market.perpAssetIndex,
            token: market.token,
            market: markets?.[market.perpAssetIndex],
            baseLots:
              mine?.trade?.positions.find((position) => position.assetId === market.perpAssetIndex)
                ?.baseLots ?? 0n,
          }))}
          marketIndex={marketIndex}
          onMarket={setSelected}
          figures={{
            walletUsdc: desk?.walletUsdc ?? null,
            tradingCash: tradingCash ?? null,
            debt: strip?.debt ?? null,
            available: strip?.available ?? null,
          }}
          trading={trading}
          reasons={
            gates?.ticket ?? {
              deposit: null,
              borrow: null,
              repayWallet: null,
              repayTrade: null,
              withdraw: null,
              trade: null,
              sell: null,
            }
          }
          actions={actions}
          demo={false}
        />
      }
    />
  );
}
