/**
 * The online demo's fictional books, since no pool is deployed. Off unless the deployment sets
 * NEXT_PUBLIC_DEMO_DATA=1; whatever shows them says on screen that they are fictional. Nothing
 * here builds, signs or sends a transaction. Credit uses the real weights.
 */

import { creditForRows, parseUsdc } from "@vigil/client";
import type { RowName, Session, SessionState } from "@vigil/client";

import type { AccountClock } from "./chain.ts";
import type { ClockAsset } from "./clock.ts";
import { formatUsd } from "./format.ts";

export const DEMO = process.env["NEXT_PUBLIC_DEMO_DATA"] === "1";

const USD = 1_000_000n;
export const DEMO_CAP = 250_000n * USD;
export const DEMO_BORROW_RATE_BPS = 720;

/** Micro-USD everywhere. Collateral is held as a value: the demo has no price feed. */
export interface DemoBook {
  readonly collateral: Readonly<Record<string, bigint>>;
  readonly debt: bigint;
  readonly wallet: bigint;
  readonly lent: bigint;
  readonly cash: bigint;
  readonly poolDebt: bigint;
}

export const startingBook = (firstMint: string): DemoBook => ({
  collateral: { [firstMint]: 10_000n * USD },
  debt: 5_000n * USD,
  wallet: 5_000n * USD,
  lent: 0n,
  cash: 60_000n * USD,
  poolDebt: 40_000n * USD,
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

export type DemoAction =
  | { readonly kind: "deposit" | "withdraw"; readonly mint: string; readonly amount: string }
  | { readonly kind: "borrow" | "repay" | "lend" | "redeem"; readonly amount: string };

export type DemoResult =
  | { readonly ok: true; readonly book: DemoBook; readonly message: string }
  | { readonly ok: false; readonly message: string };

const refuse = (message: string): DemoResult => ({ ok: false, message });

/** The program's refusals, replayed on the fictional books. `state` null: the calendar is silent. */
export function applyDemo(
  book: DemoBook,
  action: DemoAction,
  assets: readonly ClockAsset[],
  state: SessionState | null,
): DemoResult {
  const amount = parseUsdc(action.amount);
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
