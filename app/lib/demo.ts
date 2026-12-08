/**
 * The online demo's fictional books, since the pool is empty after the launch. Off unless the deployment sets
 * NEXT_PUBLIC_DEMO_DATA=1; whatever shows them says on screen that they are fictional. Nothing
 * here builds, signs or sends a transaction. Credit uses the real weights.
 */

import { creditForRows } from "@vigil/client";
import type { RowName, Session, SessionState } from "@vigil/client";

import { readAmount } from "./amount.ts";
import type { AccountClock } from "./chain.ts";
import type { ClockAsset } from "./clock.ts";
import { formatUsd, formatUsdExact } from "./format.ts";
import { initialMarginOf, marketMaxLeverage } from "./leverage.ts";
import type { LeverageTier } from "./leverage.ts";
import { formatLots } from "./phoenix-trader.ts";

export const DEMO = process.env["NEXT_PUBLIC_DEMO_DATA"] === "1";

const USD = 1_000_000n;
export const DEMO_CAP = 250_000n * USD;
export const DEMO_BORROW_RATE_BPS = 720;

/** A fictional perp position, held the way Phoenix holds one. */
export interface DemoPerp {
  /** Negative: short. */
  readonly baseLots: bigint;
  /** Micro-USD received minus paid for `baseLots`. */
  readonly virtualQuote: bigint;
  /** Micro-USD of trading cash the position holds as initial margin, priced at its last fill. */
  readonly margin: bigint;
}

/** Micro-USD everywhere. Collateral is held as a value: the demo has no price feed for it. */
export interface DemoBook {
  readonly collateral: Readonly<Record<string, bigint>>;
  readonly debt: bigint;
  readonly wallet: bigint;
  readonly lent: bigint;
  readonly cash: bigint;
  readonly poolDebt: bigint;
  /** USDC in the fictional trading account. */
  readonly tradeCash: bigint;
  /** By the market's index in Phoenix's perp map. Filled at marks read from Phoenix. */
  readonly perps: Readonly<Record<number, DemoPerp>>;
}

export const startingBook = (firstMint: string): DemoBook => ({
  collateral: { [firstMint]: 10_000n * USD },
  debt: 5_000n * USD,
  wallet: 5_000n * USD,
  lent: 0n,
  cash: 60_000n * USD,
  poolDebt: 40_000n * USD,
  tradeCash: 0n,
  perps: {},
});

export function demoAccount(
  book: DemoBook,
  assets: readonly ClockAsset[],
  state: SessionState,
): AccountClock {
  const view = (session: Session, rows: readonly RowName[]): AccountClock["NOW"] => {
    const credit = (kind: "initial" | "maintenance"): bigint =>
      assets.reduce((sum, { mint, weights }) => {
        const value = book.collateral[mint] ?? 0n;
        return value === 0n ? sum : sum + creditForRows(weights, rows, value, kind);
      }, 0n);
    const creditInit = credit("initial");
    const creditMaint = credit("maintenance");
    return {
      flags: 0,
      session,
      nextSession: state.nextSession,
      linked: false,
      healthy: creditMaint >= book.debt,
      unixTimestamp: 0n,
      slot: 0n,
      creditInit,
      creditMaint,
      equity: 0n,
      debt: book.debt,
      buyingPower: creditInit - book.debt,
      positions: [],
    };
  };
  return {
    NOW: view(state.session, state.pre ? [state.session, state.nextSession] : [state.session]),
    OPEN: view("OPEN", ["OPEN"]),
    EXTENDED: view("EXTENDED", ["EXTENDED"]),
    NIGHT: view("NIGHT", ["NIGHT"]),
    WEEKEND: view("WEEKEND", ["WEEKEND"]),
  };
}

/** A Phoenix market as read from chain when the order is placed: the demo fills at its mark. */
export interface DemoMarket {
  readonly index: number;
  readonly symbol: string;
  readonly markTicks: bigint;
  readonly tickSize: bigint;
  readonly baseLotDecimals: number;
  /** The market's leverage tiers as read from chain. Null: not read, and the demo stays at 1x. */
  readonly leverageTiers: readonly LeverageTier[] | null;
}

export interface DemoOrder {
  readonly kind: "order";
  readonly market: DemoMarket;
  readonly side: "buy" | "sell";
  /** Shares, as typed. */
  readonly size: string;
  readonly reduceOnly: boolean;
}

export type DemoAction =
  | { readonly kind: "deposit" | "withdraw"; readonly mint: string; readonly amount: string }
  | { readonly kind: "borrow" | "repay" | "lend" | "redeem"; readonly amount: string }
  /** As the program moves cash: the loan lands in the trading account, not in the wallet. */
  | { readonly kind: "borrowTrade" | "repayTrade" | "withdrawTrade"; readonly amount: string }
  | DemoOrder;

export type DemoResult =
  | { readonly ok: true; readonly book: DemoBook; readonly message: string }
  | { readonly ok: false; readonly message: string };

const refuse = (message: string): DemoResult => ({ ok: false, message });

const magnitude = (value: bigint): bigint => (value < 0n ? -value : value);

/** What the open positions hold as margin: that trading cash cannot leave. */
const carried = (book: DemoBook): bigint =>
  Object.values(book.perps).reduce((sum, perp) => sum + perp.margin, 0n);

/**
 * A market order filled whole at the mark: the demo has no order book. It replays Phoenix's
 * initial-margin rule with the market's leverage tiers read from chain: an order that adds margin
 * is refused when the account's margin would pass its equity. Positions on other markets count at
 * the margin of their last fill and at no profit, as the demo has only this market's mark. Without
 * tiers it lets a position cost at most the trading cash (one times).
 */
function fillOrder(book: DemoBook, order: DemoOrder): DemoResult {
  const { market } = order;
  const lots = readAmount(order.size, market.baseLotDecimals);
  if (lots === null || lots === 0n) {
    return refuse(`The size has at most ${String(market.baseLotDecimals)} decimals.`);
  }
  const perLot = market.markTicks * market.tickSize;
  const held = book.perps[market.index] ?? { baseLots: 0n, virtualQuote: 0n, margin: 0n };
  const tiers = market.leverageTiers;
  const marginAt = (baseLots: bigint, virtualQuote: bigint): bigint =>
    tiers === null ? magnitude(virtualQuote) : initialMarginOf(baseLots, perLot, tiers);
  const change = order.side === "buy" ? lots : -lots;
  const reduces = held.baseLots !== 0n && held.baseLots > 0n !== change > 0n;
  if (order.reduceOnly && (!reduces || lots > magnitude(held.baseLots))) {
    return refuse(
      reduces
        ? `Refused: reduce only, and the position is ${formatLots(magnitude(held.baseLots), market.baseLotDecimals)} ${market.symbol}.`
        : "Refused: reduce only, and there is no position on the other side to reduce.",
    );
  }
  let baseLots: bigint;
  let virtualQuote: bigint;
  let realised = 0n;
  if (!reduces) {
    baseLots = held.baseLots + change;
    virtualQuote = held.virtualQuote - change * perLot;
  } else if (lots <= magnitude(held.baseLots)) {
    // The share of the cost that leaves with the lots closed; what the fill pays beyond it is profit.
    const part = (held.virtualQuote * lots) / magnitude(held.baseLots);
    realised = part - change * perLot;
    baseLots = held.baseLots + change;
    virtualQuote = held.virtualQuote - part;
  } else {
    // Through zero: the whole position closes at the mark and the rest opens there.
    realised = held.virtualQuote + held.baseLots * perLot;
    baseLots = held.baseLots + change;
    virtualQuote = -baseLots * perLot;
  }
  const next: DemoPerp = { baseLots, virtualQuote, margin: marginAt(baseLots, virtualQuote) };
  const tradeCash = book.tradeCash + realised;
  const perps: Record<number, DemoPerp> = { ...book.perps, [market.index]: next };
  if (next.baseLots === 0n) {
    // Deleting a computed key is the plain way to drop one market from the record.
    // eslint-disable-next-line @typescript-eslint/no-dynamic-delete
    delete perps[market.index];
  }
  const after = { ...book, tradeCash, perps };
  if (tradeCash < 0n) {
    return refuse("Refused: the loss is larger than the trading cash.");
  }
  if (tiers === null) {
    if (magnitude(next.baseLots) > magnitude(held.baseLots) && carried(after) > tradeCash) {
      return refuse(
        `Refused: the demo lets a position cost up to the trading cash (${formatUsd(book.tradeCash)}). Borrow into the trading account first.`,
      );
    }
  } else {
    const others = carried(book) - held.margin;
    const before = others + marginAt(held.baseLots, held.virtualQuote);
    const needed = others + next.margin;
    // Filled at the mark, the profit on this market is what the position is worth there.
    const equity = tradeCash + next.virtualQuote + next.baseLots * perLot;
    if (needed > before && needed > equity) {
      const max = marketMaxLeverage(tiers);
      return refuse(
        `Refused by Phoenix's margin rule: the account would need ${formatUsdExact(needed)} of initial margin and its equity is ${formatUsdExact(equity)}${max === null ? "" : ` (${max.toString()}x at most on ${market.symbol})`}.`,
      );
    }
  }
  const price = formatUsd(perLot * 10n ** BigInt(market.baseLotDecimals));
  return {
    ok: true,
    book: after,
    message: `${order.side === "buy" ? "Bought" : "Sold"} ${order.size} ${market.symbol} at ${price}, the Phoenix mark (demo: no order book).`,
  };
}

/** The program's refusals, replayed on the fictional books. `state` null: the calendar is silent. */
export function applyDemo(
  book: DemoBook,
  action: DemoAction,
  assets: readonly ClockAsset[],
  state: SessionState | null,
): DemoResult {
  if (action.kind === "order") return fillOrder(book, action);
  const amount = readAmount(action.amount, 6);
  if (amount === null || amount === 0n) return refuse("Type an amount above zero.");
  const done = (verb: string, change: Partial<DemoBook>): DemoResult => ({
    ok: true,
    book: { ...book, ...change },
    message: `${verb} ${formatUsd(amount)} (demo).`,
  });
  const frozen = "The calendar does not cover this instant: borrowing is frozen.";
  switch (action.kind) {
    case "deposit":
    case "withdraw": {
      const held = book.collateral[action.mint] ?? 0n;
      const next = action.kind === "deposit" ? held + amount : held - amount;
      if (next < 0n) return refuse(`Only ${formatUsd(held)} of this token is deposited.`);
      const collateral = { ...book.collateral, [action.mint]: next };
      if (action.kind === "withdraw" && book.debt > 0n) {
        if (state === null) return refuse(frozen);
        if (demoAccount({ ...book, collateral }, assets, state).NOW.buyingPower < 0n) {
          return refuse("Refused: the remaining collateral would not carry your debt.");
        }
      }
      return done(action.kind === "deposit" ? "Deposited" : "Withdrew", { collateral });
    }
    case "borrow": {
      if (state === null) return refuse(frozen);
      const power = demoAccount(book, assets, state).NOW.buyingPower;
      if (amount > power) {
        return refuse(`Refused: you can borrow up to ${formatUsd(power > 0n ? power : 0n)} now.`);
      }
      if (amount > book.cash) return refuse("Refused: the pool does not hold that much USDC.");
      return done("Borrowed", {
        debt: book.debt + amount,
        wallet: book.wallet + amount,
        cash: book.cash - amount,
        poolDebt: book.poolDebt + amount,
      });
    }
    case "borrowTrade": {
      if (state === null) return refuse(frozen);
      const power = demoAccount(book, assets, state).NOW.buyingPower;
      if (amount > power) {
        return refuse(`Refused: you can borrow up to ${formatUsd(power > 0n ? power : 0n)} now.`);
      }
      if (amount > book.cash) return refuse("Refused: the pool does not hold that much USDC.");
      return done("Borrowed into the trading account", {
        debt: book.debt + amount,
        tradeCash: book.tradeCash + amount,
        cash: book.cash - amount,
        poolDebt: book.poolDebt + amount,
      });
    }
    case "repayTrade":
    case "withdrawTrade": {
      const free = book.tradeCash - carried(book);
      if (amount > book.tradeCash) {
        return refuse(`The trading account holds ${formatUsd(book.tradeCash)}.`);
      }
      if (amount > free) {
        return refuse(
          `Refused: ${formatUsdExact(carried(book))} of the trading cash is the initial margin of your open position.`,
        );
      }
      if (action.kind === "withdrawTrade") {
        return done("Withdrew to the wallet", {
          tradeCash: book.tradeCash - amount,
          wallet: book.wallet + amount,
        });
      }
      if (amount > book.debt) return refuse(`You owe ${formatUsd(book.debt)}.`);
      return done("Repaid from the trading account", {
        debt: book.debt - amount,
        tradeCash: book.tradeCash - amount,
        cash: book.cash + amount,
        poolDebt: book.poolDebt - amount,
      });
    }
    case "repay": {
      if (amount > book.debt) return refuse(`You owe ${formatUsd(book.debt)}.`);
      if (amount > book.wallet) return refuse(`The wallet holds ${formatUsd(book.wallet)}.`);
      return done("Repaid", {
        debt: book.debt - amount,
        wallet: book.wallet - amount,
        cash: book.cash + amount,
        poolDebt: book.poolDebt - amount,
      });
    }
    case "lend": {
      if (amount > book.wallet) return refuse(`The wallet holds ${formatUsd(book.wallet)}.`);
      if (book.cash + book.poolDebt + amount > DEMO_CAP) return refuse("Refused: lending cap.");
      return done("Lent", {
        lent: book.lent + amount,
        wallet: book.wallet - amount,
        cash: book.cash + amount,
      });
    }
    case "redeem": {
      if (amount > book.lent) return refuse(`You have ${formatUsd(book.lent)} lent.`);
      if (amount > book.cash) return refuse("Refused: that USDC is lent out right now.");
      return done("Redeemed", {
        lent: book.lent - amount,
        wallet: book.wallet + amount,
        cash: book.cash - amount,
      });
    }
  }
}
