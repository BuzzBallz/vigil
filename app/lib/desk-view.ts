/**
 * What the Borrow terminal draws, as plain rows and figures. Built from chain reads in real mode
 * and from the fictional book priced at chain reads in demo mode; the panels do not know which.
 * No I/O, no formatting.
 */

import { creditForRows } from "@vigil/client";
import type { Asset, HealthView, RowName, Session, SessionState } from "@vigil/client";

import type { ClockAsset } from "./clock.ts";
import type { DemoBook } from "./demo.ts";
import { demoAccount } from "./demo.ts";
import type { DeskAccount, DeskLive, Markets } from "./desk.ts";
import type { DeskMarket, Exposure } from "./leverage.ts";
import { valuePosition } from "./phoenix-trader.ts";
import type { PerpPosition, PositionValue, TraderMargin } from "./phoenix-trader.ts";
import { tokenOf } from "./tokens.ts";
import { lowestWeight, weightLines } from "./weight-rows.ts";

export interface PerpRow {
  readonly key: string;
  /** The owner's trading account, or the account the program hedges from. */
  readonly account: "trading" | "hedge";
  readonly assetId: number;
  /** Null: the market could not be read, so the row carries its size in lots and no price. */
  readonly market: DeskMarket | null;
  readonly baseLots: bigint;
  readonly value: PositionValue | null;
}

function rowsOf(
  account: PerpRow["account"],
  positions: readonly PerpPosition[],
  markets: Markets,
): PerpRow[] {
  return positions.flatMap((position) => {
    if (position.baseLots === 0n) return [];
    const market = markets[position.assetId] ?? null;
    return [
      {
        key: `${account}-${String(position.assetId)}`,
        account,
        assetId: position.assetId,
        market,
        baseLots: position.baseLots,
        value: market === null ? null : valuePosition(position, market),
      },
    ];
  });
}

/** The trading account's positions first, then the program's hedge. */
export function perpRows(live: Pick<DeskLive, "trade" | "hedge" | "markets">): PerpRow[] {
  return [
    ...rowsOf("trading", live.trade?.positions ?? [], live.markets),
    ...rowsOf("hedge", live.hedge?.positions ?? [], live.markets),
  ];
}

export interface CollateralRow {
  readonly mint: string;
  readonly token: string;
  /** Raw units and the token's decimals. Null: the book holds a value, not tokens. */
  readonly amount: { readonly raw: bigint; readonly decimals: number } | null;
  /** Micro-USD, as the program values it. */
  readonly value: bigint;
  /** Basis points of the value that count towards the borrow limit, now and in the next session. */
  readonly weightNowBps: number | null;
  readonly weightNextBps: number | null;
  /** Micro-USD of credit now. */
  readonly credit: bigint;
  /** Micro-USD of the position the program has hedged. Null: not reported. */
  readonly hedged: bigint | null;
}

const bps = (part: bigint, whole: bigint): number | null =>
  whole <= 0n ? null : Number((part * 10_000n) / whole);

export function collateralRows(desk: DeskAccount): CollateralRow[] {
  const { health, borrower } = desk;
  if (health === null) return [];
  return health.now.positions.map((position) => {
    const next = health.next?.positions.find((candidate) => candidate.mint === position.mint);
    const decimals = borrower.collaterals.find(
      (candidate) => candidate.asset.mint === position.mint,
    )?.asset.decimals;
    return {
      mint: position.mint,
      token: tokenOf(position.mint),
      amount: decimals === undefined ? null : { raw: position.amountRaw, decimals },
      value: position.value,
      weightNowBps: bps(position.creditInit, position.value),
      weightNextBps: next === undefined ? null : bps(next.creditInit, next.value),
      credit: position.creditInit,
      hedged: position.hedged,
    };
  });
}

export interface StripView {
  readonly session: Session | null;
  readonly nextSession: Session | null;
  /** Micro-USD of collateral, as the program values it. */
  readonly collateralValue: bigint;
  /** The credit over the value, in basis points: now and as if the next session were in force. */
  readonly weightNowBps: number | null;
  readonly weightNextBps: number | null;
  /** The most that can be owed now: initial credit plus the hedge account's equity. */
  readonly borrowLimit: bigint;
  readonly borrowLimitNext: bigint | null;
  /** What can still be borrowed now, never negative. */
  readonly available: bigint;
  readonly debt: bigint;
  /** 0 to 1: how far the account is from failing maintenance. */
  readonly healthLevel: number;
  /** Micro-USD between the maintenance cover and the debt: negative, the account can be de-risked. */
  readonly healthMargin: bigint;
  readonly healthy: boolean;
}

const positive = (value: bigint): bigint => (value > 0n ? value : 0n);
const ratio = (part: bigint, whole: bigint): number =>
  whole <= 0n ? 0 : Math.min(1, Math.max(0, Number((part * 10_000n) / whole) / 10_000));
const sum = (values: readonly bigint[]): bigint =>
  values.reduce((total, value) => total + value, 0n);

/** `value` and `credit` of the collateral under each view, when the view lists positions. */
function stripOf(
  now: HealthView,
  next: HealthView | null,
  collateral: { readonly value: bigint; readonly creditNext: bigint | null },
): StripView {
  const cover = now.creditMaint + now.equity;
  return {
    session: now.session,
    nextSession: now.nextSession,
    collateralValue: collateral.value,
    weightNowBps: bps(now.creditInit, collateral.value),
    weightNextBps:
      collateral.creditNext === null ? null : bps(collateral.creditNext, collateral.value),
    borrowLimit: positive(now.creditInit + now.equity),
    borrowLimitNext: next === null ? null : positive(next.creditInit + next.equity),
    available: positive(now.buyingPower),
    debt: now.debt,
    healthLevel: ratio(cover - now.debt, cover),
    healthMargin: cover - now.debt,
    healthy: now.healthy,
  };
}

/** Null: there is no margin account to read figures from. */
export function accountStrip(desk: DeskAccount): StripView | null {
  if (desk.health === null) return null;
  const { now, next } = desk.health;
  return stripOf(now, next, {
    value: sum(now.positions.map((position) => position.value)),
    creditNext: next === null ? null : next.creditInit,
  });
}

/** One collateral token of the demo, with the Phoenix market that prices its perp. */
export interface DemoListing {
  readonly mint: string;
  readonly perpAssetIndex: number | null;
}

export interface DemoDesk {
  readonly strip: StripView;
  readonly collateral: readonly CollateralRow[];
  readonly perps: readonly PerpRow[];
}

/**
 * The fictional book as the terminal's rows: credit from the real weight tables under the real
 * session, positions valued at the marks read from Phoenix.
 */
export function demoDesk(
  book: DemoBook,
  assets: readonly ClockAsset[],
  state: SessionState,
  markets: Markets,
): DemoDesk {
  const account = demoAccount(book, assets, state);
  const nextRows: readonly RowName[] = [state.nextSession];
  const nowRows: readonly RowName[] = state.pre
    ? [state.session, state.nextSession]
    : [state.session];
  const collateral = assets.flatMap((asset): CollateralRow[] => {
    const value = book.collateral[asset.mint] ?? 0n;
    if (value === 0n) return [];
    const credit = creditForRows(asset.weights, nowRows, value, "initial");
    return [
      {
        mint: asset.mint,
        token: asset.token,
        amount: null,
        value,
        weightNowBps: bps(credit, value),
        weightNextBps: bps(creditForRows(asset.weights, nextRows, value, "initial"), value),
        credit,
        hedged: null,
      },
    ];
  });
  const next = account[state.nextSession];
  return {
    strip: stripOf({ ...account.NOW, session: state.session }, next, {
      value: sum(collateral.map((row) => row.value)),
      creditNext: next.creditInit,
    }),
    collateral,
    perps: rowsOf(
      "trading",
      Object.entries(book.perps).map(([index, perp]) => ({
        assetId: Number(index),
        baseLots: perp.baseLots,
        virtualQuoteLots: perp.virtualQuote,
      })),
      markets,
    ),
  };
}

/** The rows of one account that carry a mark, as leverage counts them. */
export function exposures(rows: readonly PerpRow[], account: PerpRow["account"]): Exposure[] {
  return rows.flatMap((row) =>
    row.account !== account || row.market === null
      ? []
      : [
          {
            assetId: row.assetId,
            lots: row.baseLots,
            perLot: row.market.markTicks * row.market.tickSize,
            tiers: row.market.leverageTiers,
          },
        ],
  );
}

/**
 * What backs an account's positions, in micro-USD: its cash plus the unrealised PnL of its rows at
 * the marks on screen. With Phoenix's margin view, Phoenix's `effectiveCollateral` is the figure,
 * moved by how far the unrealised PnL went since Phoenix reported it (`unrealizedPnl`): the view is
 * read with the account, the marks every few seconds.
 */
export function accountEquity(
  cash: bigint,
  rows: readonly PerpRow[],
  account: PerpRow["account"],
  margin: TraderMargin | null,
): bigint {
  const pnl = sum(rows.map((row) => (row.account === account ? (row.value?.pnl ?? 0n) : 0n)));
  return margin === null ? cash + pnl : margin.effectiveCollateral - margin.unrealizedPnl + pnl;
}

/** The unrealised profit of the rows that could be valued, and whether some could not. */
export function totalPnl(rows: readonly PerpRow[]): {
  readonly pnl: bigint;
  readonly partial: boolean;
} {
  return {
    pnl: sum(rows.map((row) => row.value?.pnl ?? 0n)),
    partial: rows.some((row) => row.value === null),
  };
}

/**
 * What a small position of a token counts for, in basis points: under the rows in force now (both
 * sides of a boundary inside the PRE window) and under the next session's row.
 */
export function tokenWeights(
  weights: Asset["weights"],
  state: SessionState,
): { readonly nowBps: number | null; readonly nextBps: number | null } {
  const lines = weightLines(weights, null, state);
  const now: readonly RowName[] = state.pre ? [state.session, state.nextSession] : [state.session];
  return {
    nowBps: lowestWeight(lines, now, "initial"),
    nextBps: lowestWeight(lines, [state.nextSession], "initial"),
  };
}
