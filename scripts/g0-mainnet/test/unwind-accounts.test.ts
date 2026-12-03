/**
 * The decoders the unwind uses, against the fixture's account snapshots and
 * `view_health` return data (LiteSVM, the program's own bytes) and a real
 * mainnet lookup table saved on 3 Dec 2026.
 */

import { address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { base64ToBytes } from "../src/bytes.ts";
import { SPL_TOKEN_2022_PROGRAM_ID } from "../src/constants.ts";
import {
  decodeAsset,
  decodeHealthRecord,
  decodeLookupTable,
  decodeMarginAccount,
  decodeNumArenas,
  decodePool,
  decodeTokenAccount,
  LOOKUP_TABLE_ACTIVE,
} from "../src/unwind/accounts.ts";
import { AccountDecodeError } from "../src/unwind/errors.ts";
import { deriveOwnerKeys } from "../src/unwind/keys.ts";
import { syntheticAddress } from "./helpers.ts";
import { cannedLookupTable } from "./unwind-setup.ts";
import {
  call,
  fixtureNetwork,
  fixtureOwner,
  instructionOf,
  named,
  snapshotAccount,
} from "./unwind-fixture.ts";

const keys = await deriveOwnerKeys(fixtureNetwork, fixtureOwner);
const begin = instructionOf(call("unwind", "unwind:"), "begin_unwind");
const tslax = named(begin, "mint");

describe("Pool", () => {
  it("decodes the recorded addresses of the fixture's pool", () => {
    const pool = decodePool(snapshotAccount("unwind", "after the unwind", "pool"));
    expect(pool.usdcMint).toBe(fixtureNetwork.usdcMint);
    expect(pool.phusdMint).toBe(fixtureNetwork.phusdMint);
    expect(pool.usdcVault).toBe(keys.usdcVault);
    expect(pool.phusdTransit).toBe(keys.phusdTransit);
    expect(pool.phoenixGlobalVault).toBe(fixtureNetwork.phusdGlobalVault);
    expect(pool.perpAssetMap).toBe(fixtureNetwork.perpAssetMap);
    expect(pool.withdrawQueue).toBe(fixtureNetwork.withdrawQueue);
    expect(pool.borrowingPaused).toBe(false);
  });

  it("refuses another account's bytes and a short buffer", () => {
    expect(() =>
      decodePool(snapshotAccount("unwind", "after the unwind", "margin_account")),
    ).toThrow(AccountDecodeError);
    expect(() =>
      decodePool(snapshotAccount("unwind", "after the unwind", "pool").subarray(0, 471)),
    ).toThrow(AccountDecodeError);
  });
});

describe("MarginAccount", () => {
  it("decodes the position, the debt and the links after the fixture's unwind", () => {
    const margin = decodeMarginAccount(
      snapshotAccount("unwind", "after the unwind", "margin_account"),
    );
    expect(margin.owner).toBe(fixtureOwner);
    expect(margin.pool).toBe(keys.pool);
    expect(margin.linked).toBe(true);
    expect(margin.hedgeTrader).toBe(keys.hedgeTrader);
    expect(margin.tradeTrader).toBe(keys.tradeTrader);
    expect(margin.tradePhusd).toBe(keys.tradePhusd);
    expect(margin.recovery).toBe("Active");
    expect(margin.positions.map((p) => p.mint)).toEqual([tslax]);
    expect(margin.debtShares > 0n).toBe(true);
  });

  it("sees the 20 TSLAx the fixture's unwind sold leave the position", () => {
    const after = decodeMarginAccount(
      snapshotAccount("unwind", "after the unwind", "margin_account"),
    );
    const deposited = decodeMarginAccount(
      snapshotAccount("borrower_and_weekend_hedge", "after deposit", "margin_account"),
    );
    // Both desks deposit 100 TSLAx (10,000,000,000 raw units); the unwind sells 2,000,000,000.
    expect(deposited.positions[0]?.amount).toBe(10_000_000_000n);
    expect(after.positions[0]?.amount).toBe(8_000_000_000n);
  });

  it("refuses a margin account of another layout version", () => {
    const data = snapshotAccount("unwind", "after the unwind", "margin_account");
    data[189] = 4;
    expect(() => decodeMarginAccount(data)).toThrow(/layout version 4/);
  });
});

describe("Asset", () => {
  it("decodes the token program, the decimals and the perp link", () => {
    const asset = decodeAsset(snapshotAccount("unwind", "after the unwind", "asset (TSLAx)"));
    const hedge = instructionOf(call("hedge_cash", "withdraw_from_hedge"), "withdraw_from_hedge");
    expect(asset.mint).toBe(tslax);
    expect(asset.pool).toBe(keys.pool);
    expect(asset.tokenProgram).toBe(SPL_TOKEN_2022_PROGRAM_ID);
    expect(asset.decimals).toBe(8);
    expect(asset.orderbook).toBe(named(hedge, "orderbook"));
    expect(asset.splineCollection).toBe(named(hedge, "spline_collection"));
    expect(asset.delisted).toBe(false);
  });
});

describe("view_health's return data", () => {
  it("decodes the fixture's record: one position, debt and credits", () => {
    const healthCall = call("borrower_and_weekend_hedge", "view_health");
    expect(healthCall.return_data_base64).not.toBeNull();
    const record = decodeHealthRecord(base64ToBytes(healthCall.return_data_base64 ?? ""));
    expect(record.positions).toHaveLength(1);
    expect(record.positions[0]?.mint).toBe(tslax);
    expect(record.debt).toBe(11_500_000_000n);
    expect(record.status & 0b111).toBe(0b111);
    expect(record.initialExcess).toBe(
      BigInt.asIntN(64, record.cInit + record.equity - record.debt),
    );
  });

  it("refuses a record whose length does not match its count", () => {
    const healthCall = call("borrower_and_weekend_hedge", "view_health");
    const bytes = base64ToBytes(healthCall.return_data_base64 ?? "");
    expect(() => decodeHealthRecord(bytes.subarray(0, bytes.length - 1))).toThrow(
      AccountDecodeError,
    );
  });
});

describe("address lookup tables and token accounts", () => {
  it("decodes a real mainnet table: active, with its addresses", () => {
    const table = cannedLookupTable("E28C");
    const view = decodeLookupTable(table.data);
    expect(view.deactivationSlot).toBe(LOOKUP_TABLE_ACTIVE);
    expect(view.addresses.length).toBe((table.data.length - 56) / 32);
    expect(view.addresses).toContain(address("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"));
  });

  it("refuses data that is not a table", () => {
    const data = new Uint8Array(56 + 32);
    expect(() => decodeLookupTable(data)).toThrow(/state tag 0/);
  });

  it("decodes a token account's mint, owner and amount", () => {
    const data = new Uint8Array(165);
    data.set(new Uint8Array(32).fill(0x51), 0);
    data.set(new Uint8Array(32).fill(0x52), 32);
    new DataView(data.buffer).setBigUint64(64, 25_449_294n, true);
    expect(decodeTokenAccount(data)).toEqual({
      mint: syntheticAddress(0x51),
      owner: syntheticAddress(0x52),
      amount: 25_449_294n,
    });
    expect(() => decodeTokenAccount(data.subarray(0, 100))).toThrow(AccountDecodeError);
  });

  it("reads num_arenas at byte 52 of a trader index header", () => {
    const header = new Uint8Array(64);
    header[52] = 3;
    expect(decodeNumArenas(header)).toBe(3);
    expect(() => decodeNumArenas(header.subarray(0, 53))).toThrow(AccountDecodeError);
  });
});
