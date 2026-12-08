/**
 * Why a step of the Borrow terminal cannot run, in words. A step that is off is never just grey:
 * its button carries the reason. No I/O.
 */

import { COLLATERAL_FLAGS } from "@vigil/client";
import type { SessionState } from "@vigil/client";

import type { DemoBook } from "./demo.ts";
import type { DeskAccount } from "./desk.ts";
import { formatUsdExact } from "./format.ts";
import { formatLeverage, formatLeverageShort } from "./leverage.ts";
import type { OrderPlan, SizingGap } from "./leverage.ts";

/** One reason per step of the ticket. Null: the step can run. */
export interface TicketReasons {
  readonly deposit: string | null;
  readonly borrow: string | null;
  readonly repayWallet: string | null;
  readonly repayTrade: string | null;
  readonly withdraw: string | null;
  readonly trade: string | null;
  readonly sell: string | null;
}

export interface SetupReasons {
  readonly open: string | null;
  readonly link: string | null;
}

export const NOT_ALLOWLISTED =
  "This wallet is not on the pool's allowlist: while the launch is guarded, only an allowed wallet can open an account, deposit or borrow.";

export const TABLE_CLOSED =
  "The program's lookup table was closed when the launch was exited on 7 Dec 2026. The sale must fit one transaction and cannot be assembled until a new table is opened.";

export const DEMO_NO_SALE =
  "Not replayed in the demo: the sale is a real swap on Jupiter, and the demo sends nothing.";

export interface GateInput {
  readonly desk: DeskAccount;
  /** Micro-USD in the Phoenix trading account. Null: there is none, or it was not read. */
  readonly tradingCash: bigint | null;
  /** The trading account holds a perp position. */
  readonly hasPosition: boolean;
}

/**
 * The program's own conditions, read before the wallet is asked: the allowlist stops opening an
 * account, depositing and borrowing while the pool is guarded; it never stops a repayment, a
 * withdrawal from the trading account or an order on Phoenix.
 */
export function deskGates({ desk, tradingCash, hasPosition }: GateInput): {
  readonly setup: SetupReasons;
  readonly ticket: TicketReasons;
} {
  const { borrower, health } = desk;
  const { pool, margin } = borrower;
  const allow = pool.guarded && !desk.allowlisted ? NOT_ALLOWLISTED : null;
  const noAccount = margin === null ? "Open your margin account first: step 1 above." : null;
  const unlinked =
    margin !== null && !margin.linked ? "Link your account to Phoenix first: step 3 above." : null;
  const ready = noAccount ?? unlinked;
  const debt = health?.now.debt ?? 0n;
  const nothingOwed = debt === 0n ? "Nothing is owed." : null;
  const noCash =
    tradingCash === null || tradingCash <= 0n ? "The trading account holds no USDC." : null;
  const frozen =
    health !== null && (health.now.flags & COLLATERAL_FLAGS.BORROWING_FROZEN) !== 0
      ? "Borrowing is frozen for this account right now."
      : null;
  const noRoom =
    health === null || health.now.buyingPower > 0n
      ? null
      : health.now.positions.length === 0
        ? "Deposit collateral first: there is nothing to borrow against."
        : "Nothing is left to borrow at the weights in force.";
  const held = margin?.positions.some((position) => position.amount > 0n) ?? false;
  return {
    setup: {
      open: allow,
      link:
        margin === null
          ? "Open the margin account first."
          : borrower.phoenixReady
            ? null
            : "The two Phoenix trader accounts are not registered yet.",
    },
    ticket: {
      deposit:
        allow ?? noAccount ?? (pool.depositsPaused ? "Deposits are paused on the pool." : null),
      borrow:
        allow ??
        ready ??
        (pool.borrowingPaused ? "Borrowing is paused on the pool." : null) ??
        frozen ??
        noRoom,
      repayWallet:
        noAccount ??
        nothingOwed ??
        (desk.walletUsdc === null ? "Your wallet has no USDC token account." : null),
      repayTrade: ready ?? nothingOwed ?? noCash,
      withdraw: ready ?? noCash,
      trade:
        ready ??
        (noCash !== null && !hasPosition
          ? "The trading account holds no USDC: borrow into it first, in the Cash tab."
          : null),
      sell:
        (desk.lookupTableOpen ? null : TABLE_CLOSED) ??
        noAccount ??
        (debt === 0n ? "Nothing is owed: there is nothing to repay." : null) ??
        (held ? null : "No collateral is deposited."),
    },
  };
}

/** The same questions asked of the fictional book. `state` null: the calendar is silent. */
export function demoGates(
  book: DemoBook,
  state: SessionState | null,
  hasMarket: boolean,
): TicketReasons {
  const nothingOwed = book.debt === 0n ? "Nothing is owed." : null;
  const noCash = book.tradeCash <= 0n ? "The trading account holds no USDC." : null;
  const hasPosition = Object.keys(book.perps).length > 0;
  return {
    deposit: null,
    borrow:
      state === null ? "The calendar does not cover this instant: borrowing is frozen." : null,
    repayWallet: nothingOwed,
    repayTrade: nothingOwed ?? noCash,
    withdraw: noCash,
    trade: !hasMarket
      ? "No Phoenix market could be read: the demo fills at the live mark and has none."
      : noCash !== null && !hasPosition
        ? "The trading account holds no USDC: borrow into it first, in the Cash tab."
        : null,
    sell: DEMO_NO_SALE,
  };
}

export const BAD_LEVERAGE =
  "A leverage is a number above zero with at most two decimals, like 5 or 2.5.";

/** A target leverage above what the market allows. Null: within it, or no maximum was read. */
export function targetReason(target: bigint, max: bigint | null, symbol: string): string | null {
  return max !== null && target > max * 100n
    ? `Phoenix allows up to ${max.toString()}x on ${symbol}.`
    : null;
}

/** Why a target leverage gives no order. */
export function sizingReason(
  gap: SizingGap,
  target: bigint,
  side: "buy" | "sell",
  symbol: string,
  lot: string,
): string {
  const at = formatLeverageShort(target);
  switch (gap) {
    case "no-equity":
      return "The trading account has no equity: there is nothing to size an order on.";
    case "no-mark":
      return "This market has no mark: no size follows from a leverage.";
    case "already-there":
      return `Your ${side === "buy" ? "long" : "short"} already takes the account to ${at} or more: there is nothing to ${side} to reach it.`;
    case "under-one-lot":
      return `At ${at} the account can hold less than one lot of ${symbol} (${lot}).`;
  }
}

/**
 * Phoenix's margin check, read before the wallet is asked: an order that adds initial margin past
 * the equity is refused on chain, so its button is off. Null: Phoenix would let it through, as far
 * as the figures on screen tell.
 */
export function leverageReason(plan: OrderPlan, equity: bigint, symbol: string): string | null {
  if (!plan.overLimit || plan.initialMarginAfter === null) return null;
  const after = plan.leverageAfter === null ? "" : `, ${formatLeverage(plan.leverageAfter)}`;
  const max =
    plan.maxLeverage === null
      ? ""
      : ` Phoenix allows ${plan.maxLeverage.toString()}x on ${symbol}.`;
  return `Above the limit${after}: the account would need ${formatUsdExact(plan.initialMarginAfter)} of initial margin and its equity is ${formatUsdExact(equity)}.${max}`;
}
