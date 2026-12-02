import { mkdtempSync, readFileSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { MAINNET_GENESIS_HASH, MAINNET_USDC_MINT, PHOENIX_PROGRAM_ID } from "../src/constants.ts";
import { ReceiptError } from "../src/errors.ts";
import { deriveAddresses } from "../src/pda.ts";
import {
  buildReceipt,
  RECEIPT_SCHEMA,
  receiptFileName,
  receiptsDirectory,
  writeReceipt,
} from "../src/receipt.ts";
import type { ReceiptInput } from "../src/receipt.ts";
import { decodeTraderHeader } from "../src/trader-header.ts";
import { apiResponseFor, encodeTraderAccount, syntheticAddress } from "./helpers.ts";

const owner = syntheticAddress(0x11);
const derived = await deriveAddresses(
  address("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY"),
  MAINNET_USDC_MINT,
  owner,
);
const signature =
  "5cdub4yUAPi1KGoc4dFA4v6UpJB9HE6kG6h5zmLFM9M6KQdfqFzZctAieYRyJLzjjWH6uFYR7ht3w8EEmPVFceZv";
const header = decodeTraderHeader(
  encodeTraderAccount({
    key: derived.hedgeTrader.address,
    authority: derived.hedgeAuthority.address,
  }),
);

const input: ReceiptInput = {
  writtenAt: new Date("2026-12-02T10:00:00.000Z"),
  role: "hedge",
  derived,
  feePayer: owner,
  apiBaseUrl: "https://perp-api.phoenix.trade",
  buildResponse: apiResponseFor({
    feePayer: owner,
    authority: derived.hedgeAuthority.address,
    traderAccount: derived.hedgeTrader.address,
  }),
  sendResponse: null,
  messageSha256: "ab".repeat(32),
  signature,
  confirmationStatus: "finalized",
  transaction: {
    slot: 476_400_000,
    blockTime: 1_796_205_600,
    err: null,
    fee: 10_000n,
    accountKeys: [owner, derived.hedgeTrader.address],
    preBalances: [100_000_000n, 0n],
    postBalances: [72_110_960n, 27_879_040n],
    computeUnitsConsumed: 26_083,
  },
  simulation: {
    slot: 476_399_990,
    unitsConsumed: 26_083,
    feePayerLamportsBefore: 100_000_000n,
    feePayerLamportsAfter: 72_110_960n,
    feePayerDebit: 27_889_040n,
    reportedFee: 10_000n,
    balanceSource: "simulation pre/post balances",
    allBalancesChecked: true,
    programsInvoked: [PHOENIX_PROGRAM_ID],
    feePayerTokenAccountCount: 0,
    traderLamports: 27_879_040n,
    traderDataLength: 5360,
    traderHeader: header,
  },
  traderAfter: { slot: 476_400_005, lamports: 27_879_040n, dataLength: 5360, header, problems: [] },
};

describe("buildReceipt", () => {
  const receipt = buildReceipt(input);

  it("records the signature, the slot, the addresses and the decoded header", () => {
    expect(receipt.schema).toBe(RECEIPT_SCHEMA);
    expect(receipt.cluster).toBe("mainnet-beta");
    expect(receipt.genesisHash).toBe(MAINNET_GENESIS_HASH);
    expect(receipt.writtenAt).toBe("2026-12-02T10:00:00.000Z");
    expect(receipt.addresses).toEqual({
      programId: derived.programId,
      usdcMint: MAINNET_USDC_MINT,
      owner,
      pool: derived.pool.address,
      marginAccount: derived.marginAccount.address,
      authority: derived.hedgeAuthority.address,
      authorityBump: derived.hedgeAuthority.bump,
      traderAccount: derived.hedgeTrader.address,
      feePayer: owner,
    });
    expect(receipt.transaction).toEqual({
      signature,
      slot: 476_400_000,
      blockTime: 1_796_205_600,
      confirmationStatus: "finalized",
      messageSha256: "ab".repeat(32),
      feeLamports: "10000",
      feePayerDebitLamports: "27889040",
      computeUnitsConsumed: 26_083,
    });
    expect(receipt.traderAccountAfter).toMatchObject({
      readAtSlot: 476_400_005,
      lamports: "27879040",
      dataLength: 5360,
      problems: [],
      header: {
        authority: derived.hedgeAuthority.address,
        positionAuthority: derived.hedgeAuthority.address,
        capabilityFlags: 62,
        preferenceBits: 2,
        maxPositions: 128,
      },
    });
    expect(receipt.phoenixApi.buildRegisterIxsResponse).toEqual(input.buildResponse);
    expect(receipt.phoenixApi.sendRegisterIxsResponse).toBeNull();
  });

  it("is plain JSON: no bigint, no byte array", () => {
    expect(JSON.parse(JSON.stringify(receipt))).toEqual(receipt);
  });

  it("holds nothing secret and no machine path", () => {
    const keys = new Set<string>();
    const strings: string[] = [];
    const walk = (value: unknown): void => {
      if (typeof value === "string") {
        strings.push(value);
      } else if (Array.isArray(value)) {
        value.forEach(walk);
      } else if (typeof value === "object" && value !== null) {
        for (const [key, child] of Object.entries(value)) {
          keys.add(key);
          walk(child);
        }
      }
    };
    walk(receipt);
    for (const key of keys) {
      expect(key).not.toMatch(/key(pair)?path|secret|private|rpc|wallet|transactionBase64/i);
    }
    // The only URL is the Phoenix API origin; no path of this machine appears.
    expect(strings.filter((value) => value.includes("://"))).toEqual([
      "https://perp-api.phoenix.trade",
    ]);
    expect(strings.filter((value) => value.startsWith("/") || value.startsWith("~"))).toEqual([]);
  });

  it("leaves the debit empty when the fee payer is not in the transaction's balances", () => {
    const other = buildReceipt({ ...input, feePayer: syntheticAddress(0x66) });
    expect(other.transaction.feePayerDebitLamports).toBeNull();
  });
});

describe("writeReceipt", () => {
  const receipt = buildReceipt(input);
  const directory = join(mkdtempSync(join(tmpdir(), "g0-receipt-test-")), "docs", "receipts");

  it("names the file after the role and the signature", () => {
    expect(receiptFileName(receipt)).toBe("g0-mainnet-hedge-5cdub4yUAPi1KGoc.json");
  });

  it("creates the folder and writes the receipt", () => {
    const path = writeReceipt(receipt, directory);
    expect(path).toBe(join(directory, "g0-mainnet-hedge-5cdub4yUAPi1KGoc.json"));
    expect(readdirSync(directory)).toEqual(["g0-mainnet-hedge-5cdub4yUAPi1KGoc.json"]);
    expect(JSON.parse(readFileSync(path, "utf8"))).toEqual(receipt);
  });

  it("never overwrites an existing receipt", () => {
    expect(() => writeReceipt(receipt, directory)).toThrow(ReceiptError);
  });

  it("defaults to docs/receipts at the repository root", () => {
    expect(receiptsDirectory().endsWith("/docs/receipts/")).toBe(true);
    expect(receiptsDirectory()).not.toContain("scripts");
  });
});
