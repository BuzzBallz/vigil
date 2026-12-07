/**
 * Pins what the Borrow and Lend pages ask a wallet to sign against what mainnet accepted.
 *
 * `fixtures/mainnet-transactions-20261207.json` holds the ten transactions a browser wallet signed
 * through the app's build 3606a99 on 7 Dec 2026, as the cluster stores them, with the pool, margin
 * account and asset accounts their builders read. Each test rebuilds one transaction from those
 * accounts and the amount that was typed, and compares program, account order, account roles and
 * data with the stored one. Open and link were never sent from the app (the account existed): they
 * are compared with the operator tool's transactions of 4 Dec, which are in the same file.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import { address, getBase64Encoder, isSignerRole, isWritableRole } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";
import {
  PROGRAM_ID,
  decodeAsset,
  decodeMarginAccount,
  decodePool,
  deriveAddresses,
  lendInstruction,
  parseTokenAmount,
  parseUsdc,
  redeemInstruction,
} from "@vigil/client";
import type { PerpMarket } from "@vigil/client";

import {
  CASH_UNITS,
  ORDER_UNITS,
  TOLERANCE_BPS,
  cashInstructions,
  depositInstructions,
  linkPhoenixInstructions,
  openAccountInstructions,
  orderInstructions,
} from "../lib/borrow-actions.ts";
import { assembleBorrower, lenderAccounts } from "../lib/chain.ts";
import type { BorrowerState } from "../lib/chain.ts";

interface StoredAccount {
  readonly pubkey: string;
  readonly signer: boolean;
  readonly writable: boolean;
}
interface StoredInstruction {
  readonly program: string;
  readonly accounts: readonly StoredAccount[];
  readonly dataHex: string;
}
interface StoredTransaction {
  readonly kind: string;
  readonly signature: string;
  readonly error: unknown;
  readonly feePayer: string;
  readonly instructions: readonly StoredInstruction[];
}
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
  readonly transactions: readonly StoredTransaction[];
  readonly operatorTransactions: readonly StoredTransaction[];
}

const fixture = JSON.parse(
  readFileSync(new URL("./fixtures/mainnet-transactions-20261207.json", import.meta.url), "utf8"),
) as Fixture;

const COMPUTE_BUDGET = "ComputeBudget111111111111111111111111111111";
/** `SetComputeUnitLimit(200_000)`: what the wallet added where the app sets no limit. */
const WALLET_DEFAULT_LIMIT = "02400d0300";

const hex = (bytes: Instruction["data"]): string =>
  Array.from(bytes ?? [], (byte) => byte.toString(16).padStart(2, "0")).join("");
const bytesOf = (stored: StoredData): Uint8Array =>
  Uint8Array.from(getBase64Encoder().encode(stored.dataBase64));

const owner = address(fixture.owner);
const pool = decodePool(bytesOf(fixture.accounts.pool));
const tslax = decodeAsset(bytesOf(fixture.accounts.tslaxAsset));
/** The account is empty again since the exit: the collateral of the evening is put back. */
const marginThen = {
  ...decodeMarginAccount(bytesOf(fixture.accounts.marginAccount)),
  positions: [{ mint: tslax.mint, amount: 500_000n, hedgeFloorBps: 0 }],
};

async function borrower(): Promise<BorrowerState> {
  return assembleBorrower({
    pool,
    derived: await deriveAddresses(PROGRAM_ID as Address, pool.usdcMint, owner),
    margin: marginThen,
    phoenixReady: true,
    assets: [{ address: address(fixture.accounts.tslaxAsset.address), account: tslax }],
  });
}

function stored(kind: string, nth = 0): StoredTransaction {
  const found = fixture.transactions.filter((transaction) => transaction.kind === kind)[nth];
  assert.ok(found, `no stored ${kind} transaction number ${String(nth)}`);
  assert.equal(found.error, null);
  return found;
}

function assertSameInstruction(
  built: Instruction | undefined,
  recorded: StoredInstruction | undefined,
  feePayer: string,
): void {
  assert.ok(built);
  assert.ok(recorded);
  assert.equal(built.programAddress, recorded.program);
  assert.equal(hex(built.data), recorded.dataHex);
  const accounts = built.accounts ?? [];
  assert.deepEqual(
    accounts.map((meta) => meta.address),
    recorded.accounts.map((meta) => meta.pubkey),
  );
  for (const [index, meta] of accounts.entries()) {
    const was: StoredAccount | undefined = recorded.accounts[index];
    assert.ok(was);
    assert.equal(isSignerRole(meta.role), was.signer, `signer flag of account ${String(index)}`);
    // A message stores one writable flag per account, and the fee payer's is always set.
    if (meta.address !== feePayer) {
      assert.equal(isWritableRole(meta.role), was.writable, `writable of account ${String(index)}`);
    }
  }
}

/** The app sent a limit and one instruction; the wallet put its unit price in front. */
function assertSameWithLimit(built: readonly Instruction[], recorded: StoredTransaction): void {
  assert.equal(built.length, 2);
  assert.equal(recorded.instructions.length, 3);
  const [price, limit, instruction] = recorded.instructions;
  assert.ok(price);
  assert.equal(price.program, COMPUTE_BUDGET);
  assert.equal(price.dataHex.slice(0, 2), "03");
  assertSameInstruction(built[0], limit, recorded.feePayer);
  assertSameInstruction(built[1], instruction, recorded.feePayer);
}

/** The app sent one instruction; the wallet put its unit price and its own limit in front. */
function assertSameAlone(built: readonly Instruction[], recorded: StoredTransaction): void {
  assert.equal(built.length, 1);
  assert.equal(recorded.instructions.length, 3);
  const [price, limit, instruction] = recorded.instructions;
  assert.ok(price && limit);
  assert.equal(price.dataHex.slice(0, 2), "03");
  assert.equal(limit.dataHex, WALLET_DEFAULT_LIMIT);
  assertSameInstruction(built[0], instruction, recorded.feePayer);
}

/** The amount as the forms read it. */
function usdc(text: string): bigint {
  const atoms = parseUsdc(text);
  assert.ok(atoms !== null);
  return atoms;
}

/** Only the mark is read from the market at send time; the rest never changes. */
const tslaMarket = (markTicks: bigint): PerpMarket => ({
  symbol: "TSLA",
  markTicks,
  orderbook: tslax.perp.orderbook,
  tickSize: 10n,
  baseLotDecimals: 3,
  afterHours: false,
});

void describe("the Borrow page's transactions, against what mainnet accepted on 7 Dec 2026", () => {
  void it("keeps the limits and the tolerance the accepted transactions carried", () => {
    assert.equal(CASH_UNITS, 400_000);
    assert.equal(ORDER_UNITS, 400_000);
    assert.equal(TOLERANCE_BPS, 100);
  });

  void it("deposits 0.005 TSLAx as one instruction", async () => {
    const state = await borrower();
    const [collateral] = state.collaterals;
    assert.ok(collateral);
    // As the form does it: the typed amount, in the decimals the listed asset declares.
    const raw = parseTokenAmount("0.005", collateral.asset.decimals);
    assert.equal(raw, 500_000n);
    assertSameAlone(depositInstructions(state, collateral, raw), stored("deposit"));
  });

  void it("borrows 0.4 USDC into the trading account", async () => {
    assertSameWithLimit(
      await cashInstructions(await borrower(), "borrow", usdc("0.4")),
      stored("borrow"),
    );
  });

  void it("repays from the wallet", async () => {
    assertSameWithLimit(
      await cashInstructions(await borrower(), "repayWallet", usdc("0.5")),
      stored("repay"),
    );
  });

  void it("withdraws 0.39 USDC from the trading account", async () => {
    assertSameWithLimit(
      await cashInstructions(await borrower(), "withdraw", usdc("0.39")),
      stored("withdraw-from-trade"),
    );
  });

  // The mark is not stored in a transaction: each one below is the only mark whose 1% limit
  // rounds to the limit the stored order carries (36,989 ticks to buy, 36,254 to sell).
  void it("buys 0.001 TSLA on the perp, at most 1% above the mark", async () => {
    const state = await borrower();
    const [collateral] = state.collaterals;
    assert.ok(collateral);
    const order = orderInstructions(state, collateral, tslaMarket(36_622n), {
      side: "buy",
      size: "0.001",
      reduceOnly: false,
    });
    assert.equal(order.lots, 1n);
    assert.equal(order.limitTicks, 36_989n);
    assertSameWithLimit(order.instructions, stored("trade-buy"));
  });

  void it("sells 0.001 TSLA reduce only, at most 1% below the mark", async () => {
    const state = await borrower();
    const [collateral] = state.collaterals;
    assert.ok(collateral);
    const order = orderInstructions(state, collateral, tslaMarket(36_621n), {
      side: "sell",
      size: "0.001",
      reduceOnly: true,
    });
    assert.equal(order.limitTicks, 36_254n);
    assertSameWithLimit(order.instructions, stored("trade-sell"));
  });

  void it("refuses a size finer than one lot instead of rounding it", async () => {
    const state = await borrower();
    const [collateral] = state.collaterals;
    assert.ok(collateral);
    assert.throws(
      () =>
        orderInstructions(state, collateral, tslaMarket(36_622n), {
          side: "buy",
          size: "0.0001",
          reduceOnly: false,
        }),
      /at most 3 decimals/,
    );
  });

  void it("opens and links the account as the operator tool did on 4 Dec", async () => {
    const state = await borrower();
    const [open, link] = fixture.operatorTransactions;
    assert.ok(open && link);
    assert.equal(open.kind, "open-account");
    assert.equal(link.kind, "link-phoenix");
    assertSameInstruction(openAccountInstructions(state)[0], open.instructions[1], open.feePayer);
    assertSameInstruction(linkPhoenixInstructions(state)[0], link.instructions[1], link.feePayer);
    assert.equal(openAccountInstructions(state).length, 1);
    assert.equal(linkPhoenixInstructions(state).length, 1);
  });
});

void describe("the Lend page's transactions, against what mainnet accepted on 7 Dec 2026", () => {
  void it("lends 1 USDC, in both sessions", async () => {
    const accounts = await lenderAccounts(owner, address(fixture.accounts.pool.address), pool);
    assertSameAlone([lendInstruction(accounts, usdc("1"))], stored("lend", 0));
    assertSameAlone([lendInstruction(accounts, usdc("1"))], stored("lend", 1));
  });

  void it("redeems all the shares held", async () => {
    const accounts = await lenderAccounts(owner, address(fixture.accounts.pool.address), pool);
    assertSameAlone([redeemInstruction(accounts, 333_333_333n)], stored("redeem", 0));
    assertSameAlone([redeemInstruction(accounts, 250_000_000n)], stored("redeem", 1));
  });
});
