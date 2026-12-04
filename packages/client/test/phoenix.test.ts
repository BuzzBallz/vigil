import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";

import { AccountRole, address, getBase16Encoder } from "@solana/kit";
import type { Address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { HEADER_ONLY_TRADER_LISTS } from "../src/cash.ts";
import {
  PERP_MAP_ENTRY_LEN,
  PERP_MAP_HEADER_LEN,
  decodePerpMarket,
  limitTicks,
  microUsdPerShare,
  perpEntryOffset,
  placeMarketOrderInstruction,
} from "../src/phoenix.ts";

const root = (path: string): URL => new URL(`../../../${path}`, import.meta.url);

interface Receipt {
  readonly arguments?: unknown;
  readonly transaction: {
    readonly instructions: readonly {
      readonly dataHex: string;
      readonly accounts: readonly { pubkey: string; signer: boolean; writable: boolean }[];
    }[];
  };
}

describe("placeMarketOrderInstruction", () => {
  it.each([
    ["trade-SQKbiBDq9yk3moSc", { side: "buy", limitTicks: 41_600n, reduceOnly: false }],
    ["trade-5VvdnhS8CL87sZpc", { side: "sell", limitTicks: 40_700n, reduceOnly: true }],
  ] as const)("rebuilds the order of mainnet receipt %s", (name, order) => {
    const receipt = JSON.parse(readFileSync(root(`docs/receipts/${name}.json`), "utf8")) as Receipt;
    const sent = receipt.transaction.instructions[1];
    if (!sent) throw new Error("no order in the receipt");
    const key = (index: number): Address => address(sent.accounts[index]?.pubkey ?? "");
    const built = placeMarketOrderInstruction(
      {
        signer: key(3),
        traderAccount: key(4),
        perpAssetMap: key(5),
        orderbook: key(8),
        splineCollection: key(9),
      },
      { ...order, lots: 2n },
      HEADER_ONLY_TRADER_LISTS,
    );
    expect(built.data).toEqual(getBase16Encoder().encode(sent.dataHex));
    expect(
      built.accounts?.map((account) => ({
        pubkey: account.address,
        signer: account.role === AccountRole.READONLY_SIGNER,
        writable: account.role === AccountRole.WRITABLE,
      })),
    ).toEqual(sent.accounts.map(({ pubkey, signer, writable }) => ({ pubkey, signer, writable })));
  });
});

describe("decodePerpMarket", () => {
  const map = new Uint8Array(
    gunzipSync(readFileSync(root("tests/fixtures/perp-asset-map/mainnet.bin.gz"))),
  );
  const meta = JSON.parse(
    readFileSync(root("tests/fixtures/perp-asset-map/mainnet.json"), "utf8"),
  ) as {
    api_market: Record<string, { assetId: number; baseLotsDecimals: number; marketPubkey: string }>;
  };

  it("reads the TSLA entry of the real mainnet map as Phoenix's API describes it", () => {
    const tsla = meta.api_market["TSLA"];
    if (!tsla) throw new Error("no TSLA in the fixture");
    const offset = perpEntryOffset(tsla.assetId);
    const market = decodePerpMarket(
      map.slice(0, PERP_MAP_HEADER_LEN),
      map.slice(offset, offset + PERP_MAP_ENTRY_LEN),
    );
    expect(market).toMatchObject({
      symbol: "TSLA",
      orderbook: tsla.marketPubkey,
      baseLotDecimals: tsla.baseLotsDecimals,
    });
    const usd = Number(microUsdPerShare(market, market.markTicks)) / 1e6;
    expect(usd).toBeGreaterThan(100);
    expect(usd).toBeLessThan(1_000);
  });

  it("rounds a limit away from the mark on both sides", () => {
    expect(limitTicks(41_001n, "buy", 100)).toBe(41_412n);
    expect(limitTicks(41_001n, "sell", 100)).toBe(40_590n);
  });
});
