import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { address, getBase64Encoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import {
  PROGRAM_ID,
  decodeAsset,
  decodeMarginAccount,
  decodePool,
  deriveAddresses,
} from "@vigil/client";
import type { HealthView, MarginAccount, Pool, SessionState } from "@vigil/client";

import { assembleBorrower } from "../lib/chain.ts";
import { startingBook } from "../lib/demo.ts";
import type { DeskAccount } from "../lib/desk.ts";
import {
  DEMO_NO_SALE,
  NOT_ALLOWLISTED,
  TABLE_CLOSED,
  deskGates,
  demoGates,
} from "../lib/desk-gates.ts";

interface StoredData {
  readonly address: string;
  readonly dataBase64: string;
}
interface Fixture {
  readonly owner: string;
  readonly accounts: {
    readonly pool: StoredData;
    readonly marginAccount: StoredData;
    readonly tslaxAsset: StoredData;
  };
}

/** The accounts as mainnet held them on 7 Dec 2026: a guarded pool, a linked and empty account. */
const fixture = JSON.parse(
  readFileSync(new URL("./fixtures/mainnet-transactions-20261207.json", import.meta.url), "utf8"),
) as Fixture;
const bytesOf = (stored: StoredData): Uint8Array =>
  Uint8Array.from(getBase64Encoder().encode(stored.dataBase64));

const owner = address(fixture.owner);
const pool = decodePool(bytesOf(fixture.accounts.pool));
const tslax = decodeAsset(bytesOf(fixture.accounts.tslaxAsset));
const empty = decodeMarginAccount(bytesOf(fixture.accounts.marginAccount));
const funded: MarginAccount = {
  ...empty,
  positions: [{ mint: tslax.mint, amount: 500_000n, hedgeFloorBps: 0 }],
};

const view = (change: Partial<HealthView>): HealthView => ({
  flags: 0,
  session: "EXTENDED",
  nextSession: "NIGHT",
  linked: true,
  healthy: true,
  unixTimestamp: 0n,
  slot: 0n,
  creditInit: 0n,
  creditMaint: 0n,
  equity: 0n,
  debt: 0n,
  buyingPower: 0n,
  positions: [],
  ...change,
});
const collateral: HealthView["positions"][number] = {
  mint: tslax.mint,
  amountRaw: 500_000n,
  value: 1_840_000n,
  creditInit: 1_580_000n,
  hedged: 0n,
  flags: 0,
};

interface Shape {
  readonly pool?: Pool;
  readonly margin?: MarginAccount | null;
  readonly phoenixReady?: boolean;
  readonly allowlisted?: boolean;
  readonly lookupTableOpen?: boolean;
  readonly walletUsdc?: bigint | null;
  readonly now?: HealthView | null;
}

async function desk(shape: Shape = {}): Promise<DeskAccount> {
  const now = shape.now === undefined ? view({}) : shape.now;
  return {
    borrower: await assembleBorrower({
      pool: shape.pool ?? pool,
      derived: await deriveAddresses(PROGRAM_ID as Address, pool.usdcMint, owner),
      margin: shape.margin === undefined ? empty : shape.margin,
      phoenixReady: shape.phoenixReady ?? true,
      assets: [{ address: address(fixture.accounts.tslaxAsset.address), account: tslax }],
    }),
    allowlisted: shape.allowlisted ?? true,
    lookupTableOpen: shape.lookupTableOpen ?? true,
    walletUsdc: shape.walletUsdc === undefined ? 14_867_764n : shape.walletUsdc,
    walletTokens: {},
    health: now === null ? null : { now, next: null },
    tradeMargin: null,
    readAt: 0,
  };
}

void describe("why a step of the terminal cannot run", () => {
  void it("reads a guarded pool in the fixture", () => {
    assert.equal(pool.guarded, true);
    assert.equal(empty.linked, true);
  });

  void it("stops a wallet off the allowlist from opening, depositing and borrowing, and from nothing else", async () => {
    const gates = deskGates({
      desk: await desk({
        allowlisted: false,
        margin: funded,
        now: view({ debt: 400_000n, buyingPower: 1_000_000n, positions: [collateral] }),
      }),
      tradingCash: 400_000n,
      hasPosition: false,
    });
    assert.equal(gates.setup.open, NOT_ALLOWLISTED);
    assert.equal(gates.ticket.deposit, NOT_ALLOWLISTED);
    assert.equal(gates.ticket.borrow, NOT_ALLOWLISTED);
    // Leaving is never gated: repaying, taking cash back, an order on Phoenix, the sale.
    assert.equal(gates.ticket.repayWallet, null);
    assert.equal(gates.ticket.repayTrade, null);
    assert.equal(gates.ticket.withdraw, null);
    assert.equal(gates.ticket.trade, null);
    assert.equal(gates.ticket.sell, null);
  });

  void it("lets an allowed wallet through the same steps", async () => {
    const gates = deskGates({
      desk: await desk({
        margin: funded,
        now: view({ buyingPower: 1_000_000n, positions: [collateral] }),
      }),
      tradingCash: null,
      hasPosition: false,
    });
    assert.equal(gates.setup.open, null);
    assert.equal(gates.ticket.deposit, null);
    assert.equal(gates.ticket.borrow, null);
  });

  void it("ignores the allowlist once the pool is no longer guarded", async () => {
    const gates = deskGates({
      desk: await desk({
        pool: { ...pool, guarded: false },
        allowlisted: false,
        margin: funded,
        now: view({ buyingPower: 1_000_000n, positions: [collateral] }),
      }),
      tradingCash: null,
      hasPosition: false,
    });
    assert.equal(gates.ticket.deposit, null);
    assert.equal(gates.ticket.borrow, null);
  });

  void it("says what is missing on an account with no debt and no cash", async () => {
    const { ticket } = deskGates({
      desk: await desk(),
      tradingCash: 0n,
      hasPosition: false,
    });
    assert.equal(ticket.deposit, null);
    assert.equal(ticket.borrow, "Deposit collateral first: there is nothing to borrow against.");
    assert.equal(ticket.repayWallet, "Nothing is owed.");
    assert.equal(ticket.repayTrade, "Nothing is owed.");
    assert.equal(ticket.withdraw, "The trading account holds no USDC.");
    assert.equal(
      ticket.trade,
      "The trading account holds no USDC: borrow into it first, in the Cash tab.",
    );
    assert.equal(ticket.sell, "Nothing is owed: there is nothing to repay.");
  });

  void it("lets an open position be reduced when the cash is gone", async () => {
    const { ticket } = deskGates({ desk: await desk(), tradingCash: 0n, hasPosition: true });
    assert.equal(ticket.trade, null);
  });

  void it("tells collateral with no room left from no collateral at all", async () => {
    const { ticket } = deskGates({
      desk: await desk({
        margin: funded,
        now: view({ debt: 1_580_000n, buyingPower: 0n, positions: [collateral] }),
      }),
      tradingCash: 1_580_000n,
      hasPosition: false,
    });
    assert.equal(ticket.borrow, "Nothing is left to borrow at the weights in force.");
  });

  void it("puts the closed lookup table before every other reason of the sale", async () => {
    const closed = { lookupTableOpen: false } as const;
    const owing = view({ debt: 400_000n, positions: [collateral] });
    for (const shape of [
      { ...closed, margin: funded, now: owing },
      { ...closed, margin: null, now: null },
      closed,
    ]) {
      const { ticket } = deskGates({
        desk: await desk(shape),
        tradingCash: 0n,
        hasPosition: false,
      });
      assert.equal(ticket.sell, TABLE_CLOSED);
    }
    const open = deskGates({
      desk: await desk({ margin: empty, now: view({ debt: 400_000n }) }),
      tradingCash: 0n,
      hasPosition: false,
    });
    assert.equal(open.ticket.sell, "No collateral is deposited.");
  });

  void it("asks for the set-up steps in their order", async () => {
    const none = deskGates({
      desk: await desk({ margin: null, now: null, phoenixReady: false }),
      tradingCash: null,
      hasPosition: false,
    });
    assert.equal(none.setup.link, "Open the margin account first.");
    assert.equal(none.ticket.deposit, "Open your margin account first: step 1 above.");
    assert.equal(none.ticket.borrow, "Open your margin account first: step 1 above.");
    assert.equal(none.ticket.repayWallet, "Open your margin account first: step 1 above.");

    const unlinked = { ...empty, linked: false };
    const unregistered = deskGates({
      desk: await desk({ margin: unlinked, phoenixReady: false }),
      tradingCash: null,
      hasPosition: false,
    });
    assert.equal(
      unregistered.setup.link,
      "The two Phoenix trader accounts are not registered yet.",
    );
    const registered = deskGates({
      desk: await desk({ margin: unlinked }),
      tradingCash: null,
      hasPosition: false,
    });
    assert.equal(registered.setup.link, null);
    // Collateral can go in before the link; cash and orders wait for it.
    assert.equal(registered.ticket.deposit, null);
    assert.equal(registered.ticket.borrow, "Link your account to Phoenix first: step 3 above.");
    assert.equal(registered.ticket.trade, "Link your account to Phoenix first: step 3 above.");
  });

  void it("reports a pause set on the pool and a wallet with no USDC account", async () => {
    const paused = deskGates({
      desk: await desk({
        pool: { ...pool, depositsPaused: true, borrowingPaused: true },
        margin: funded,
        walletUsdc: null,
        now: view({ debt: 400_000n, buyingPower: 1_000_000n, positions: [collateral] }),
      }),
      tradingCash: null,
      hasPosition: false,
    });
    assert.equal(paused.ticket.deposit, "Deposits are paused on the pool.");
    assert.equal(paused.ticket.borrow, "Borrowing is paused on the pool.");
    assert.equal(paused.ticket.repayWallet, "Your wallet has no USDC token account.");
  });
});

void describe("the same questions asked of the demo book", () => {
  const start = startingBook(tslax.mint);
  const extended: SessionState = {
    session: "EXTENDED",
    nextBoundary: 0,
    nextSession: "NIGHT",
    pre: false,
  };

  void it("never replays the sale and needs cash before a first order", () => {
    const gates = demoGates(start, extended, true);
    assert.equal(gates.sell, DEMO_NO_SALE);
    assert.equal(gates.deposit, null);
    assert.equal(gates.borrow, null);
    assert.equal(gates.withdraw, "The trading account holds no USDC.");
    assert.equal(
      gates.trade,
      "The trading account holds no USDC: borrow into it first, in the Cash tab.",
    );
  });

  void it("freezes borrowing when the calendar is silent and says when no mark was read", () => {
    assert.equal(
      demoGates(start, null, true).borrow,
      "The calendar does not cover this instant: borrowing is frozen.",
    );
    assert.equal(
      demoGates(start, extended, false).trade,
      "No Phoenix market could be read: the demo fills at the live mark and has none.",
    );
  });

  void it("opens the cash steps once the book holds trading cash", () => {
    const funded = { ...start, debt: start.debt + 1_000_000n, tradeCash: 1_000_000n };
    const gates = demoGates(funded, extended, true);
    assert.equal(gates.repayTrade, null);
    assert.equal(gates.withdraw, null);
    assert.equal(gates.trade, null);
  });
});
