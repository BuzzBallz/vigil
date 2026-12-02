import { describe, expect, it } from "vitest";

import { SYSTEM_PROGRAM_ID } from "../src/constants.ts";
import { deriveTraderAccount } from "../src/pda.ts";
import { decodeTraderHeader } from "../src/trader-header.ts";
import {
  freshRegistrationProblems,
  inspectTraderAccount,
  linkProblems,
} from "../src/trader-state.ts";
import type { HeaderFields } from "./helpers.ts";
import { encodeTraderAccount, syntheticAddress, traderAccountInfo } from "./helpers.ts";

const authority = syntheticAddress(0x21);
const address = (await deriveTraderAccount(authority)).address;
const expected = { address, authority };
const good: HeaderFields = { key: address, authority };

const header = (fields: Partial<HeaderFields>): ReturnType<typeof decodeTraderHeader> =>
  decodeTraderHeader(encodeTraderAccount({ ...good, ...fields }));

describe("linkProblems mirrors validate_trader_header", () => {
  it("accepts a freshly registered and activated account", () => {
    expect(linkProblems(header({}), expected)).toEqual([]);
    expect(freshRegistrationProblems(header({}), expected)).toEqual([]);
  });

  it.each<[string, Partial<HeaderFields>, string]>([
    ["another key", { key: syntheticAddress(9) }, "header key"],
    ["another authority", { authority: syntheticAddress(9) }, "authority is"],
    ["pda_index 1", { pdaIndex: 1 }, "not the cross account"],
    ["subaccount_index 1", { subaccountIndex: 1 }, "not the cross account"],
    ["flags 0x6", { capabilityFlags: 0x6 }, "not activated"],
    ["no withdraw capability", { capabilityFlags: 0x1e }, "lack withdraw"],
    ["max_positions 31", { maxPositions: 31 }, "max_positions is 31"],
    ["max_positions 129", { maxPositions: 129 }, "max_positions is 129"],
    ["swap gate open", { preferenceBits: 0 }, "preference bit 1"],
    ["only the sweep bit", { preferenceBits: 1 }, "preference bit 1"],
  ])("reports %s", (_name, fields, fragment) => {
    const problems = linkProblems(header(fields), expected);
    expect(problems).toHaveLength(1);
    expect(problems[0]).toContain(fragment);
  });

  it.each<[string, Partial<HeaderFields>]>([
    ["max_positions 32", { maxPositions: 32 }],
    ["flags 0x3f", { capabilityFlags: 0x3f }],
    ["flags 0x3c", { capabilityFlags: 0x3c }],
    ["both preference bits", { preferenceBits: 3 }],
    ["a delegate", { positionAuthority: syntheticAddress(9) }],
    ["collateral", { quoteLotCollateral: 5n }],
  ])("accepts %s, as link_phoenix does", (_name, fields) => {
    expect(linkProblems(header(fields), expected)).toEqual([]);
  });
});

describe("freshRegistrationProblems is stricter", () => {
  it.each<[string, Partial<HeaderFields>, string]>([
    ["max_positions 32", { maxPositions: 32 }, "we registered 128"],
    ["a delegate", { positionAuthority: syntheticAddress(9) }, "position authority is already set"],
    ["collateral", { quoteLotCollateral: 5n }, "collateral is 5"],
  ])("reports %s", (_name, fields, fragment) => {
    const problems = freshRegistrationProblems(header(fields), expected);
    expect(problems).toHaveLength(1);
    expect(problems[0]).toContain(fragment);
  });
});

describe("inspectTraderAccount", () => {
  it("absent", () => {
    expect(inspectTraderAccount(null, expected)).toEqual({ kind: "absent" });
  });

  it("lamports sent to the address by a stranger: occupied, not Phoenix", () => {
    const state = inspectTraderAccount(
      {
        lamports: 1_000_000n,
        owner: SYSTEM_PROGRAM_ID,
        data: new Uint8Array(0),
        executable: false,
      },
      expected,
    );
    expect(state).toEqual({
      kind: "not-phoenix",
      owner: SYSTEM_PROGRAM_ID,
      lamports: 1_000_000n,
      dataLength: 0,
    });
  });

  it("owned by Phoenix but not a trader account", () => {
    const info = traderAccountInfo(good);
    const state = inspectTraderAccount({ ...info, data: new Uint8Array(5360) }, expected);
    expect(state.kind).toBe("undecodable");
  });

  it("registered and ready", () => {
    const state = inspectTraderAccount(traderAccountInfo(good), expected);
    expect(state.kind).toBe("registered");
    if (state.kind !== "registered") {
      throw new Error("unreachable");
    }
    expect(state.activated).toBe(true);
    expect(state.problems).toEqual([]);
    expect(state.dataLength).toBe(5360);
    expect(state.lamports).toBe(27_879_040n);
  });

  it("pre-registered by a stranger with 32 positions and no activation", () => {
    const state = inspectTraderAccount(
      traderAccountInfo({ ...good, capabilityFlags: 0x6, preferenceBits: 0, maxPositions: 32 }),
      expected,
    );
    if (state.kind !== "registered") {
      throw new Error("unreachable");
    }
    expect(state.activated).toBe(false);
    expect(state.problems).toHaveLength(2);
  });
});
