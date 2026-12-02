/**
 * The header decoder against three accounts read from mainnet.
 *
 * The expected values do not come from this decoder: they are what Phoenix's
 * own API reported for the same accounts (`GET /v1/view/trader/{address}`),
 * and, for the position authority of the delegated account, account 5 of its
 * `DelegateTrader` transaction. See `expectedSources` in the fixture.
 */

import { address, isOffCurveAddress } from "@solana/kit";
import { describe, expect, it } from "vitest";
import { z } from "zod";

import { base64ToBytes } from "../src/bytes.ts";
import { PHOENIX_PROGRAM_ID, TRADER_ACCOUNT_SPACE } from "../src/constants.ts";
import { AccountStateError } from "../src/errors.ts";
import { deriveTraderAccount } from "../src/pda.ts";
import {
  capabilityNames,
  decodeTraderHeader,
  hasCapabilities,
  isDelegated,
  positionAuthoritySwapDisabled,
  preferenceNames,
  REQUIRED_CAPABILITIES,
  TRADER_HEADER_LENGTH,
  traderHeaderToJson,
} from "../src/trader-header.ts";
import { inspectTraderAccount, linkProblems } from "../src/trader-state.ts";
import { encodeTraderAccount, readFixture } from "./helpers.ts";

const fixtureSchema = z.object({
  slot: z.number().int(),
  accounts: z
    .array(
      z.object({
        label: z.string(),
        address: z.string(),
        lamports: z.number().int(),
        owner: z.string(),
        space: z.number().int(),
        dataBase64: z.string(),
        authorityIsOffCurve: z.boolean(),
        expected: z.object({
          key: z.string(),
          authority: z.string(),
          capabilityFlags: z.number().int(),
          maxPositions: z.number().int(),
          pdaIndex: z.number().int(),
          subaccountIndex: z.number().int(),
          lastDepositSlot: z.number().int(),
          quoteLotCollateral: z.number().int(),
          positionAuthority: z.string(),
          preferenceBits: z.number().int(),
        }),
      }),
    )
    .length(3),
});

const fixture = fixtureSchema.parse(readFixture("trader-accounts-mainnet.json"));
const [pdaOwned, delegated, notActivated] = fixture.accounts;
if (pdaOwned === undefined || delegated === undefined || notActivated === undefined) {
  throw new Error("three fixture accounts are expected");
}

describe.each(fixture.accounts)("mainnet account: $label", (account) => {
  const data = base64ToBytes(account.dataBase64);
  const header = decodeTraderHeader(data);

  it("is a full Phoenix cross account", () => {
    expect(account.owner).toBe(PHOENIX_PROGRAM_ID);
    expect(data).toHaveLength(account.space);
    expect(data).toHaveLength(TRADER_ACCOUNT_SPACE);
  });

  it("decodes to what Phoenix's API reports", () => {
    expect(header.key).toBe(account.expected.key);
    expect(header.authority).toBe(account.expected.authority);
    expect(header.capabilityFlags).toBe(account.expected.capabilityFlags);
    expect(header.maxPositions).toBe(account.expected.maxPositions);
    expect(header.pdaIndex).toBe(account.expected.pdaIndex);
    expect(header.subaccountIndex).toBe(account.expected.subaccountIndex);
    expect(header.lastDepositSlot).toBe(BigInt(account.expected.lastDepositSlot));
    expect(header.quoteLotCollateral).toBe(BigInt(account.expected.quoteLotCollateral));
    expect(header.positionAuthority).toBe(account.expected.positionAuthority);
    expect(header.preferenceBits).toBe(account.expected.preferenceBits);
  });

  it("has a key equal to its own address", () => {
    expect(header.key).toBe(account.address);
  });

  it("sits at the PDA of the decoded authority and indexes", async () => {
    // Independent of the fixture's expectations: wrong offsets for the authority
    // or for the two indexes would derive another address.
    const derived = await deriveTraderAccount(
      header.authority,
      header.pdaIndex,
      header.subaccountIndex,
    );
    expect(derived.address).toBe(account.address);
  });

  it("round-trips through the test encoder used by the fakes", () => {
    const encoded = encodeTraderAccount({
      key: header.key,
      authority: header.authority,
      positionAuthority: header.positionAuthority,
      capabilityFlags: header.capabilityFlags,
      preferenceBits: header.preferenceBits,
      maxPositions: header.maxPositions,
      pdaIndex: header.pdaIndex,
      subaccountIndex: header.subaccountIndex,
      quoteLotCollateral: header.quoteLotCollateral,
    });
    const again = decodeTraderHeader(encoded);
    expect({ ...again, lastDepositSlot: header.lastDepositSlot }).toEqual(header);
  });
});

describe("what each mainnet account means", () => {
  const decode = (
    account: (typeof fixture.accounts)[number],
  ): ReturnType<typeof decodeTraderHeader> => decodeTraderHeader(base64ToBytes(account.dataBase64));

  it("activated account with an off-curve (PDA) authority", () => {
    const header = decode(pdaOwned);
    expect(pdaOwned.authorityIsOffCurve).toBe(true);
    expect(isOffCurveAddress(header.authority)).toBe(true);
    expect(header.capabilityFlags).toBe(0x3e);
    expect(hasCapabilities(header, REQUIRED_CAPABILITIES)).toBe(true);
    expect(positionAuthoritySwapDisabled(header)).toBe(true);
    expect(isDelegated(header)).toBe(false);
    expect(capabilityNames(header.capabilityFlags)).toEqual([
      "place-limit",
      "place-market",
      "risk-increase",
      "deposit",
      "withdraw",
    ]);
    expect(preferenceNames(header.preferenceBits)).toEqual(["disable-position-authority-swap"]);
    expect(
      linkProblems(header, { address: address(pdaOwned.address), authority: header.authority }),
    ).toEqual([]);
  });

  it("delegated account: the position authority differs from the authority", () => {
    const header = decode(delegated);
    expect(isDelegated(header)).toBe(true);
    expect(header.positionAuthority).not.toBe(header.authority);
    expect(traderHeaderToJson(header).delegated).toBe(true);
  });

  it("registered but not activated: flags 0x6 lack deposit and withdraw", () => {
    const header = decode(notActivated);
    expect(header.capabilityFlags).toBe(0x6);
    expect(hasCapabilities(header, REQUIRED_CAPABILITIES)).toBe(false);
    expect(positionAuthoritySwapDisabled(header)).toBe(false);
    const state = inspectTraderAccount(
      {
        lamports: BigInt(notActivated.lamports),
        owner: PHOENIX_PROGRAM_ID,
        data: base64ToBytes(notActivated.dataBase64),
        executable: false,
      },
      { address: address(notActivated.address), authority: header.authority },
    );
    expect(state.kind).toBe("registered");
    if (state.kind !== "registered") {
      throw new Error("unreachable");
    }
    expect(state.activated).toBe(false);
    expect(state.problems).toHaveLength(2);
    expect(state.problems[0]).toContain("not activated");
    expect(state.problems[0]).toContain("risk-increase, deposit, withdraw");
    expect(state.problems[1]).toContain("preference bit 1");
  });

  it("is refused for an authority that is not the account's", () => {
    const header = decode(pdaOwned);
    const problems = linkProblems(header, {
      address: address(pdaOwned.address),
      authority: address(delegated.expected.authority),
    });
    expect(problems).toHaveLength(1);
    expect(problems[0]).toContain("authority is");
  });
});

describe("decodeTraderHeader on bad input", () => {
  const data = base64ToBytes(pdaOwned.dataBase64);

  it("refuses data shorter than the header", () => {
    expect(() => decodeTraderHeader(data.subarray(0, TRADER_HEADER_LENGTH - 1))).toThrow(
      AccountStateError,
    );
  });

  it("accepts exactly the header", () => {
    expect(decodeTraderHeader(data.subarray(0, TRADER_HEADER_LENGTH)).key).toBe(pdaOwned.address);
  });

  it("refuses another discriminant", () => {
    const tampered = Uint8Array.from(data);
    tampered[0] = (tampered[0] ?? 0) ^ 0xff;
    expect(() => decodeTraderHeader(tampered)).toThrow(AccountStateError);
  });

  it("reads from a view with a non-zero byte offset", () => {
    const padded = new Uint8Array(data.length + 7);
    padded.set(data, 7);
    expect(decodeTraderHeader(padded.subarray(7))).toEqual(decodeTraderHeader(data));
  });

  it("names unknown bits instead of hiding them", () => {
    expect(capabilityNames(0x40 | 0x04)).toEqual(["place-market", "unknown-bits-0x40"]);
    expect(preferenceNames(0)).toEqual([]);
  });
});
