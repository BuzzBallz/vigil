/**
 * The allowlist against two recordings of Phoenix's `build-register-ixs`:
 *
 * - `build-register-two-pdas.recorded.json`: the response recorded on
 *   2026-12-01 for two authorities and one fee payer. That recording replaced
 *   the random authority and fee payer by the labels AUTH and PAYER, so the
 *   authority behind each recorded `traderPda` is unknown. The test puts our
 *   own parties back in: the labels become our fee payer and authority, and
 *   the recorded trader PDA becomes the PDA we derive for that authority.
 *   Everything else (programs, order, signer and writable flags, data,
 *   global accounts, onboarder, permission account) is used as recorded.
 * - `build-register-live.json`: two raw responses recorded on 2026-12-02 with
 *   their requests, used byte for byte, including Phoenix's own trader PDAs.
 *
 * Every tampering is applied to an accepted response, so each rejection has
 * its positive control.
 */

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { describe, expect, it } from "vitest";
import { z } from "zod";

import {
  PHOENIX_ONBOARDER,
  PHOENIX_ONBOARDER_PERMISSION,
  SPL_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../src/constants.ts";
import { ConfigError, RegisterValidationError, ResponseShapeError } from "../src/errors.ts";
import type { RegisterValidationCode } from "../src/errors.ts";
import { deriveTraderAccount } from "../src/pda.ts";
import { parseBuildRegisterResponse } from "../src/phoenix-api.ts";
import type { BuildRegisterResponse } from "../src/phoenix-api.ts";
import {
  expectedRegisterInstructions,
  validateBuildRegisterResponse,
} from "../src/register-instructions.ts";
import type { RegistrationParties } from "../src/register-instructions.ts";
import { clone, hexToBytes, readFixture, syntheticAddress } from "./helpers.ts";

const recordedCallSchema = z.object({
  code: z.literal(200),
  traderPda: z.string(),
  onboarder: z.string(),
  maxPositions: z.number(),
  includeRegisterTrader: z.boolean(),
  ixs: z.array(
    z.object({
      program: z.string(),
      data: z.string(),
      keys: z.array(z.tuple([z.string(), z.boolean(), z.boolean()])),
    }),
  ),
});
const recordedSchema = z.object({ auth0: recordedCallSchema, auth1: recordedCallSchema });

const liveSchema = z.object({
  calls: z.array(
    z.object({
      request: z.object({ traderAuthority: z.string(), txFeePayer: z.string() }),
      status: z.literal(200),
      response: z.unknown(),
    }),
  ),
});

interface Case {
  readonly name: string;
  readonly parties: RegistrationParties;
  readonly response: BuildRegisterResponse;
}

async function recordedCases(): Promise<Case[]> {
  const recorded = recordedSchema.parse(readFixture("build-register-two-pdas.recorded.json"));
  const feePayer = syntheticAddress(0x11);
  const cases: Case[] = [];
  for (const [name, call, authority] of [
    ["recorded 2026-12-01, first authority", recorded.auth0, syntheticAddress(0x21)],
    ["recorded 2026-12-01, second authority", recorded.auth1, syntheticAddress(0x22)],
  ] as const) {
    const traderAccount = (await deriveTraderAccount(authority)).address;
    const substitute = (pubkey: string): string => {
      if (pubkey === "PAYER") {
        return feePayer;
      }
      if (pubkey === "AUTH") {
        return authority;
      }
      return pubkey === call.traderPda ? traderAccount : pubkey;
    };
    const response = parseBuildRegisterResponse({
      instructions: call.ixs.map((ix) => ({
        programId: ix.program,
        keys: ix.keys.map(([pubkey, isSigner, isWritable]) => ({
          pubkey: substitute(pubkey),
          isSigner,
          isWritable,
        })),
        data: [...hexToBytes(ix.data)],
      })),
      traderPda: substitute(call.traderPda),
      traderOnboarder: call.onboarder,
      txFeePayer: feePayer,
      maxPositions: call.maxPositions,
      includeRegisterTrader: call.includeRegisterTrader,
    });
    cases.push({ name, parties: { feePayer, authority, traderAccount }, response });
  }
  return cases;
}

async function liveCases(): Promise<Case[]> {
  const live = liveSchema.parse(readFixture("build-register-live.json"));
  const cases: Case[] = [];
  for (const [index, call] of live.calls.entries()) {
    const authority = address(call.request.traderAuthority);
    cases.push({
      name: `live 2026-12-02, call ${index}`,
      parties: {
        feePayer: address(call.request.txFeePayer),
        authority,
        // Derived by us, never read from the response.
        traderAccount: (await deriveTraderAccount(authority)).address,
      },
      response: parseBuildRegisterResponse(call.response),
    });
  }
  return cases;
}

const cases = [...(await recordedCases()), ...(await liveCases())];

type Tamper = (response: BuildRegisterResponse, parties: RegistrationParties) => void;

function keyAt(
  response: BuildRegisterResponse,
  instruction: number,
  account: number,
): { pubkey: Address; isSigner: boolean; isWritable: boolean } {
  const key = response.instructions[instruction]?.keys[account];
  if (key === undefined) {
    throw new Error(`test: no account ${account} in instruction ${instruction}`);
  }
  return key;
}

function instructionAt(
  response: BuildRegisterResponse,
  index: number,
): BuildRegisterResponse["instructions"][number] {
  const instruction = response.instructions[index];
  if (instruction === undefined) {
    throw new Error(`test: no instruction ${index}`);
  }
  return instruction;
}

const STRANGER = syntheticAddress(0x77);

const tamperings: readonly (readonly [string, RegisterValidationCode, Tamper])[] = [
  // Extra or missing instructions.
  [
    "an extra instruction: a second copy of the capability instruction",
    "INSTRUCTION_COUNT",
    (r) => r.instructions.push(clone(instructionAt(r, 1))),
  ],
  [
    "an extra instruction: a System transfer signed by the fee payer",
    "INSTRUCTION_COUNT",
    (r, p) =>
      r.instructions.push({
        programId: SYSTEM_PROGRAM_ID,
        keys: [
          { pubkey: p.feePayer, isSigner: true, isWritable: true },
          { pubkey: STRANGER, isSigner: false, isWritable: true },
        ],
        data: [2, 0, 0, 0, 0, 202, 154, 59, 0, 0, 0, 0],
      }),
  ],
  ["only the RegisterTrader instruction", "INSTRUCTION_COUNT", (r) => r.instructions.pop()],
  ["no instruction at all", "INSTRUCTION_COUNT", (r) => r.instructions.splice(0)],

  // Another program.
  [
    "RegisterTrader sent to another program",
    "PROGRAM_ID",
    (r) => (instructionAt(r, 0).programId = SYSTEM_PROGRAM_ID),
  ],
  [
    "the capability instruction sent to another program",
    "PROGRAM_ID",
    (r) => (instructionAt(r, 1).programId = SPL_TOKEN_PROGRAM_ID),
  ],

  // The fee payer inside the onboarder's instruction.
  [
    "the fee payer as signer in place of the onboarder",
    "FEE_PAYER_ROLE",
    (r, p) => (keyAt(r, 1, 3).pubkey = p.feePayer),
  ],
  [
    "the fee payer appended as writable signer to the onboarder's instruction",
    "FEE_PAYER_ROLE",
    (r, p) =>
      instructionAt(r, 1).keys.push({ pubkey: p.feePayer, isSigner: true, isWritable: true }),
  ],
  [
    "the fee payer appended as writable non-signer to the onboarder's instruction",
    "FEE_PAYER_ROLE",
    (r, p) =>
      instructionAt(r, 1).keys.push({ pubkey: p.feePayer, isSigner: false, isWritable: true }),
  ],
  [
    "the fee payer in place of the permission account",
    "FEE_PAYER_ROLE",
    (r, p) => (keyAt(r, 1, 4).pubkey = p.feePayer),
  ],
  [
    "the fee payer twice in RegisterTrader",
    "FEE_PAYER_ROLE",
    (r, p) => (keyAt(r, 0, 6).pubkey = p.feePayer),
  ],
  ["the two instructions in the other order", "FEE_PAYER_ROLE", (r) => r.instructions.reverse()],

  // A different authority.
  [
    "another authority in RegisterTrader",
    "ACCOUNT_PUBKEY",
    (r) => (keyAt(r, 0, 4).pubkey = STRANGER),
  ],
  ["the authority marked signer", "ACCOUNT_SIGNER", (r) => (keyAt(r, 0, 4).isSigner = true)],
  ["the authority marked writable", "ACCOUNT_WRITABLE", (r) => (keyAt(r, 0, 4).isWritable = true)],

  // A different trader PDA.
  ["another traderPda field", "TRADER_PDA_FIELD", (r) => (r.traderPda = STRANGER)],
  [
    "another trader account in RegisterTrader",
    "ACCOUNT_PUBKEY",
    (r) => (keyAt(r, 0, 5).pubkey = STRANGER),
  ],
  [
    "another trader account in the capability instruction",
    "ACCOUNT_PUBKEY",
    (r) => (keyAt(r, 1, 5).pubkey = STRANGER),
  ],

  // Altered RegisterTrader data.
  ["max_positions 64 in the data", "INSTRUCTION_DATA", (r) => (instructionAt(r, 0).data[8] = 64)],
  ["preference bits 1 in the data", "INSTRUCTION_DATA", (r) => (instructionAt(r, 0).data[12] = 1)],
  ["pda_index 1 in the data", "INSTRUCTION_DATA", (r) => (instructionAt(r, 0).data[16] = 1)],
  ["subaccount_index 1 in the data", "INSTRUCTION_DATA", (r) => (instructionAt(r, 0).data[17] = 1)],
  ["another discriminator", "INSTRUCTION_DATA", (r) => (instructionAt(r, 0).data[0] = 0)],
  ["truncated data", "INSTRUCTION_DATA", (r) => instructionAt(r, 0).data.pop()],
  ["one more data byte", "INSTRUCTION_DATA", (r) => instructionAt(r, 0).data.push(0)],
  ["another capability list", "INSTRUCTION_DATA", (r) => (instructionAt(r, 1).data[13] = 0)],

  // Other accounts and flags.
  ["the fee payer not signer", "ACCOUNT_SIGNER", (r) => (keyAt(r, 0, 3).isSigner = false)],
  ["the trader account read-only", "ACCOUNT_WRITABLE", (r) => (keyAt(r, 0, 5).isWritable = false)],
  [
    "the System program replaced",
    "ACCOUNT_PUBKEY",
    (r) => (keyAt(r, 0, 6).pubkey = SPL_TOKEN_PROGRAM_ID),
  ],
  [
    "an eighth account in RegisterTrader",
    "ACCOUNT_COUNT",
    (r) => instructionAt(r, 0).keys.push({ pubkey: STRANGER, isSigner: false, isWritable: true }),
  ],
  ["another onboarder key", "ACCOUNT_PUBKEY", (r) => (keyAt(r, 1, 3).pubkey = STRANGER)],
  ["the onboarder writable", "ACCOUNT_WRITABLE", (r) => (keyAt(r, 1, 3).isWritable = true)],
  ["the onboarder not signer", "ACCOUNT_SIGNER", (r) => (keyAt(r, 1, 3).isSigner = false)],
  ["another permission account", "ACCOUNT_PUBKEY", (r) => (keyAt(r, 1, 4).pubkey = STRANGER)],
  [
    "a ninth account in the capability instruction",
    "ACCOUNT_COUNT",
    (r) => instructionAt(r, 1).keys.push({ pubkey: STRANGER, isSigner: false, isWritable: true }),
  ],

  // Summary fields.
  ["another txFeePayer field", "FEE_PAYER_FIELD", (r) => (r.txFeePayer = STRANGER)],
  ["maxPositions 64", "MAX_POSITIONS_FIELD", (r) => (r.maxPositions = 64)],
  [
    "includeRegisterTrader false",
    "INCLUDE_REGISTER_TRADER_FIELD",
    (r) => (r.includeRegisterTrader = false),
  ],
  ["another traderOnboarder field", "ONBOARDER_FIELD", (r) => (r.traderOnboarder = STRANGER)],
];

describe.each(cases)("allowlist: $name", ({ parties, response }) => {
  it("accepts the recorded response and returns our own two instructions", () => {
    const accepted = validateBuildRegisterResponse(response, parties);
    expect(accepted).toEqual(expectedRegisterInstructions(parties));
    expect(accepted.map((instruction) => instruction.name)).toEqual([
      "RegisterTrader",
      "SetTraderCapabilitiesDelegated",
    ]);
  });

  it("matches the pinned onboarder and permission account", () => {
    expect(response.traderOnboarder).toBe(PHOENIX_ONBOARDER);
    expect(keyAt(response, 1, 4).pubkey).toBe(PHOENIX_ONBOARDER_PERMISSION);
  });

  it.each(tamperings)("rejects %s (%s)", (_name, code, tamper) => {
    const tampered = clone(response);
    tamper(tampered, parties);
    expect(tampered).not.toEqual(response);
    let thrown: unknown;
    try {
      validateBuildRegisterResponse(tampered, parties);
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(RegisterValidationError);
    expect((thrown as RegisterValidationError).code).toBe(code);
    // The untouched response is still accepted: the rejection is the tampering's.
    expect(() => validateBuildRegisterResponse(response, parties)).not.toThrow();
  });

  it("rejects a valid response when it is for another authority", () => {
    const other = syntheticAddress(0x55);
    expect(() => validateBuildRegisterResponse(response, { ...parties, authority: other })).toThrow(
      RegisterValidationError,
    );
  });

  it("rejects a valid response when we derived another trader account", () => {
    let thrown: unknown;
    try {
      validateBuildRegisterResponse(response, { ...parties, traderAccount: STRANGER });
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(RegisterValidationError);
    expect((thrown as RegisterValidationError).code).toBe("TRADER_PDA_FIELD");
  });

  it("rejects a valid response when another fee payer is ours", () => {
    let thrown: unknown;
    try {
      validateBuildRegisterResponse(response, { ...parties, feePayer: STRANGER });
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(RegisterValidationError);
    expect((thrown as RegisterValidationError).code).toBe("FEE_PAYER_FIELD");
  });
});

describe("the two recorded authorities share one fee payer", () => {
  it("has distinct trader accounts for one fee payer", () => {
    const live = cases.filter((c) => c.name.startsWith("live"));
    expect(live).toHaveLength(2);
    expect(live[0]?.parties.feePayer).toBe(live[1]?.parties.feePayer);
    expect(live[0]?.parties.traderAccount).not.toBe(live[1]?.parties.traderAccount);
  });
});

describe("parties", () => {
  const base: RegistrationParties = {
    feePayer: syntheticAddress(1),
    authority: syntheticAddress(2),
    traderAccount: syntheticAddress(3),
  };

  it("accepts three distinct addresses", () => {
    expect(() => expectedRegisterInstructions(base)).not.toThrow();
  });

  it.each([
    ["the fee payer is the onboarder", { ...base, feePayer: PHOENIX_ONBOARDER }],
    ["the fee payer is the authority", { ...base, feePayer: base.authority }],
    ["the authority is the trader account", { ...base, authority: base.traderAccount }],
    ["the fee payer is the System program", { ...base, feePayer: SYSTEM_PROGRAM_ID }],
  ])("refuses to build when %s", (_name, parties) => {
    expect(() => expectedRegisterInstructions(parties)).toThrow(ConfigError);
  });
});

describe("response schema", () => {
  const [first] = cases;
  if (first === undefined) {
    throw new Error("a case is expected");
  }
  type Json = Record<string, unknown>;
  const valid = (): Json => ({ ...clone(first.response) });
  /** The first instruction, or one of its accounts, as an untyped object to tamper with. */
  const instruction = (response: Json): Json => {
    const [found] = response["instructions"] as Json[];
    if (found === undefined) {
      throw new Error("test: no instruction");
    }
    return found;
  };
  const account = (response: Json, index: number): Json => {
    const found = (instruction(response)["keys"] as Json[])[index];
    if (found === undefined) {
      throw new Error(`test: no account ${index}`);
    }
    return found;
  };
  const data = (response: Json): number[] => instruction(response)["data"] as number[];

  it("parses the recorded response unchanged", () => {
    expect(parseBuildRegisterResponse(valid())).toEqual(first.response);
  });

  it.each<[string, (response: Json) => void]>([
    ["an unknown top-level field", (r) => (r["addressLookupTables"] = [])],
    ["a missing field", (r) => delete r["traderPda"]],
    ["instructions that are not an array", (r) => (r["instructions"] = {})],
    ["an unknown field in an instruction", (r) => (instruction(r)["lookups"] = [])],
    ["an unknown field in an account", (r) => (account(r, 0)["isInvoked"] = true)],
    ["a data byte above 255", (r) => (data(r)[0] = 256)],
    ["a negative data byte", (r) => (data(r)[0] = -1)],
    ["a fractional data byte", (r) => (data(r)[0] = 1.5)],
    ["a pubkey that is not base58", (r) => (account(r, 0)["pubkey"] = "0xnotbase58")],
    ["a pubkey of 31 bytes", (r) => (account(r, 0)["pubkey"] = "1111111111111111111111111111111")],
    ["a signer flag that is not a boolean", (r) => (account(r, 3)["isSigner"] = "true")],
  ])("refuses %s", (_name, tamper) => {
    const tampered = valid();
    tamper(tampered);
    expect(() => parseBuildRegisterResponse(tampered)).toThrow(ResponseShapeError);
  });

  it.each([null, "ok", 42, []])("refuses %j", (value) => {
    expect(() => parseBuildRegisterResponse(value)).toThrow(ResponseShapeError);
  });
});
