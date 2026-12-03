import { readFileSync } from "node:fs";

import { address, getBase64Encoder } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { PROGRAM_ID } from "../src/generated.ts";
import { decodeViewHealth, viewHealthInstruction } from "../src/view-health.ts";

const fixture = JSON.parse(
  readFileSync(
    new URL("../../../docs/contracts/fixtures/litesvm-flow.json", import.meta.url),
    "utf8",
  ),
) as {
  calls: {
    step: string;
    return_data_base64?: string;
    instructions: { program_id: string; data_hex: string; accounts: { pubkey: string }[] }[];
  }[];
};
const call = fixture.calls.find((candidate) => candidate.step.startsWith("view_health"));
const view = call?.instructions.find((candidate) => candidate.program_id === PROGRAM_ID);

describe("view_health against the LiteSVM fixture", () => {
  it("is built with the bytes and accounts the program was called with", () => {
    const keys = (view?.accounts ?? []).map((account) => address(account.pubkey));
    const [pool, marginAccount, perpAssetMap, , , calendar, hedgeTrader, , asset, mint, gti, atb] =
      keys;
    if (!pool || !marginAccount || !perpAssetMap || !calendar || !hedgeTrader) {
      throw new Error("fixture lacks an account");
    }
    if (!asset || !mint || !gti || !atb) throw new Error("fixture lacks an account");
    const built = viewHealthInstruction(
      {
        pool,
        marginAccount,
        perpAssetMap,
        calendar,
        hedgeTrader,
        positions: [{ asset, mint }],
        lists: { globalTraderIndex: [gti], activeTraderBuffer: [atb] },
      },
      null,
    );
    expect(Buffer.from(built.data ?? []).toString("hex")).toBe(view?.data_hex);
    expect(built.accounts?.map((account) => account.address)).toEqual(keys);
    const weekend = viewHealthInstruction(
      { pool, marginAccount, perpAssetMap, calendar, hedgeTrader, positions: [], lists: null },
      "WEEKEND",
    );
    expect(Array.from(weekend.data ?? []).slice(8)).toEqual([1, 3]);
  });

  it("decodes the program's return data, buying power being C_init + E - D", () => {
    const health = decodeViewHealth(getBase64Encoder().encode(call?.return_data_base64 ?? ""));
    expect(health.positions).toHaveLength(1);
    expect(health.linked).toBe(true);
    expect(health.healthy).toBe(health.creditMaint + health.equity >= health.debt);
    expect(health.debt).toBeGreaterThan(0n);
    expect(health.buyingPower).toBe(health.creditInit + health.equity - health.debt);
  });
});
