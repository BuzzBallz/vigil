/**
 * The allowlist: the only two instructions this tool will ever put in front
 * of the fee payer's key.
 *
 * `expectedRegisterInstructions` builds them from addresses we derived
 * ourselves and from pinned constants. `validateBuildRegisterResponse`
 * compares Phoenix's `build-register-ixs` response with them, field by field,
 * and throws on the first difference. The transaction is then assembled from
 * our own copy, not from the response: nothing Phoenix returned reaches the
 * signature except through an equality check.
 *
 * Instruction 0, RegisterTrader (Phoenix):
 *   0 Phoenix program, 1 log authority, 2 global config, 3 fee payer (w, s),
 *   4 authority (read-only, NOT a signer), 5 trader account (w), 6 system program
 *   data: discriminator, u32 128, u32 0, u8 0, u8 0
 *
 * Instruction 1, SetTraderCapabilitiesDelegated (Phoenix), signed by Phoenix's onboarder:
 *   0 Phoenix program, 1 log authority, 2 global config, 3 onboarder (s),
 *   4 onboarder permission (w), 5 trader account (w), 6 global trader index (w),
 *   7 active trader buffer (w)
 *   The fee payer does not appear in it at all.
 */

import { AccountRole } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import { bytesEqual, bytesToHex, hexToBytes } from "./bytes.ts";
import {
  ACTIVE_TRADER_BUFFER,
  GLOBAL_TRADER_INDEX,
  MAX_POSITIONS,
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_ONBOARDER,
  PHOENIX_ONBOARDER_PERMISSION,
  PHOENIX_PROGRAM_ID,
  REGISTER_TRADER_DATA_HEX,
  SET_TRADER_CAPABILITIES_DATA_HEX,
  SYSTEM_PROGRAM_ID,
} from "./constants.ts";
import { ConfigError, RegisterValidationError } from "./errors.ts";
import type { BuildRegisterResponse } from "./phoenix-api.ts";

export interface PlainAccountMeta {
  readonly pubkey: Address;
  readonly isSigner: boolean;
  readonly isWritable: boolean;
}

export interface PlainInstruction {
  readonly name: string;
  readonly programId: Address;
  readonly keys: readonly PlainAccountMeta[];
  readonly data: Uint8Array;
}

/** The three addresses that vary from one registration to the next. */
export interface RegistrationParties {
  readonly feePayer: Address;
  /** Our PDA, the trader authority. */
  readonly authority: Address;
  /** The trader account we derived for `authority`. */
  readonly traderAccount: Address;
}

export const REGISTER_TRADER_INDEX = 0;
export const SET_CAPABILITIES_INDEX = 1;

const readonly = (pubkey: Address): PlainAccountMeta => ({
  pubkey,
  isSigner: false,
  isWritable: false,
});
const writable = (pubkey: Address): PlainAccountMeta => ({
  pubkey,
  isSigner: false,
  isWritable: true,
});

/** Every address the two instructions name besides the three parties. */
const PINNED_ADDRESSES: readonly Address[] = [
  PHOENIX_PROGRAM_ID,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_ONBOARDER,
  PHOENIX_ONBOARDER_PERMISSION,
  GLOBAL_TRADER_INDEX,
  ACTIVE_TRADER_BUFFER,
  SYSTEM_PROGRAM_ID,
];

/** The three parties must be distinct from each other and from every pinned account. */
export function assertPartiesAreDistinct(parties: RegistrationParties): void {
  const all = [parties.feePayer, parties.authority, parties.traderAccount, ...PINNED_ADDRESSES];
  if (new Set(all).size !== all.length) {
    throw new ConfigError(
      "the fee payer, the authority and the trader account must be three distinct addresses, " +
        "none of them a Phoenix or system account (the fee payer must not be the Phoenix onboarder)",
    );
  }
}

/** The two instructions, built only from our own derivations and pinned constants. */
export function expectedRegisterInstructions(
  parties: RegistrationParties,
): readonly [PlainInstruction, PlainInstruction] {
  assertPartiesAreDistinct(parties);
  return [
    {
      name: "RegisterTrader",
      programId: PHOENIX_PROGRAM_ID,
      keys: [
        readonly(PHOENIX_PROGRAM_ID),
        readonly(PHOENIX_LOG_AUTHORITY),
        readonly(PHOENIX_GLOBAL_CONFIG),
        { pubkey: parties.feePayer, isSigner: true, isWritable: true },
        readonly(parties.authority),
        writable(parties.traderAccount),
        readonly(SYSTEM_PROGRAM_ID),
      ],
      data: hexToBytes(REGISTER_TRADER_DATA_HEX),
    },
    {
      name: "SetTraderCapabilitiesDelegated",
      programId: PHOENIX_PROGRAM_ID,
      keys: [
        readonly(PHOENIX_PROGRAM_ID),
        readonly(PHOENIX_LOG_AUTHORITY),
        readonly(PHOENIX_GLOBAL_CONFIG),
        { pubkey: PHOENIX_ONBOARDER, isSigner: true, isWritable: false },
        writable(PHOENIX_ONBOARDER_PERMISSION),
        writable(parties.traderAccount),
        writable(GLOBAL_TRADER_INDEX),
        writable(ACTIVE_TRADER_BUFFER),
      ],
      data: hexToBytes(SET_TRADER_CAPABILITIES_DATA_HEX),
    },
  ];
}

function describeMeta(meta: PlainAccountMeta): string {
  return `${meta.pubkey} (${meta.isSigner ? "signer" : "not signer"}, ${meta.isWritable ? "writable" : "read-only"})`;
}

/**
 * Accept the response only if it is exactly the two expected instructions.
 * Returns our own copy of them; throws `RegisterValidationError` otherwise.
 */
export function validateBuildRegisterResponse(
  response: BuildRegisterResponse,
  parties: RegistrationParties,
): readonly [PlainInstruction, PlainInstruction] {
  const expected = expectedRegisterInstructions(parties);

  // 1. The response's own summary fields.
  if (response.txFeePayer !== parties.feePayer) {
    throw new RegisterValidationError(
      "FEE_PAYER_FIELD",
      `txFeePayer is ${response.txFeePayer}, expected our fee payer ${parties.feePayer}`,
    );
  }
  if (response.traderPda !== parties.traderAccount) {
    throw new RegisterValidationError(
      "TRADER_PDA_FIELD",
      `traderPda is ${response.traderPda}, but we derived ${parties.traderAccount} for authority ${parties.authority}`,
    );
  }
  if (response.maxPositions !== MAX_POSITIONS) {
    throw new RegisterValidationError(
      "MAX_POSITIONS_FIELD",
      `maxPositions is ${response.maxPositions}, expected ${MAX_POSITIONS}`,
    );
  }
  if (!response.includeRegisterTrader) {
    throw new RegisterValidationError(
      "INCLUDE_REGISTER_TRADER_FIELD",
      "includeRegisterTrader is false: Phoenix considers the trader account already registered",
    );
  }
  if (response.traderOnboarder !== PHOENIX_ONBOARDER) {
    throw new RegisterValidationError(
      "ONBOARDER_FIELD",
      `traderOnboarder is ${response.traderOnboarder}, expected the pinned onboarder ${PHOENIX_ONBOARDER}`,
    );
  }

  // 2. Exactly two instructions, both on the Phoenix program.
  if (response.instructions.length !== expected.length) {
    throw new RegisterValidationError(
      "INSTRUCTION_COUNT",
      `${response.instructions.length} instructions returned, expected exactly ${expected.length}`,
    );
  }
  response.instructions.forEach((instruction, index) => {
    if (instruction.programId !== PHOENIX_PROGRAM_ID) {
      throw new RegisterValidationError(
        "PROGRAM_ID",
        `instruction ${index} targets program ${instruction.programId}, expected Phoenix ${PHOENIX_PROGRAM_ID}`,
      );
    }
  });

  // 3. The fee payer appears once, in RegisterTrader, and nowhere else.
  response.instructions.forEach((instruction, index) => {
    const occurrences = instruction.keys.filter((key) => key.pubkey === parties.feePayer);
    const allowed = index === REGISTER_TRADER_INDEX ? 1 : 0;
    if (occurrences.length !== allowed) {
      const roles = occurrences.map((key) => describeMeta(key)).join("; ");
      throw new RegisterValidationError(
        "FEE_PAYER_ROLE",
        `the fee payer appears ${occurrences.length} time(s) in instruction ${index} ` +
          `(${expected[index]?.name ?? "unknown"}), expected ${allowed}${roles === "" ? "" : `: ${roles}`}`,
      );
    }
  });

  // 4. Every account and every data byte.
  expected.forEach((want, index) => {
    const got = response.instructions[index];
    if (got === undefined) {
      throw new RegisterValidationError("INSTRUCTION_COUNT", `instruction ${index} is missing`);
    }
    if (got.keys.length !== want.keys.length) {
      throw new RegisterValidationError(
        "ACCOUNT_COUNT",
        `instruction ${index} (${want.name}) has ${got.keys.length} accounts, expected ${want.keys.length}`,
      );
    }
    want.keys.forEach((wantKey, keyIndex) => {
      const gotKey = got.keys[keyIndex];
      const where = `instruction ${index} (${want.name}), account ${keyIndex}`;
      if (gotKey === undefined) {
        throw new RegisterValidationError("ACCOUNT_COUNT", `${where} is missing`);
      }
      if (gotKey.pubkey !== wantKey.pubkey) {
        throw new RegisterValidationError(
          "ACCOUNT_PUBKEY",
          `${where} is ${gotKey.pubkey}, expected ${wantKey.pubkey}`,
        );
      }
      if (gotKey.isSigner !== wantKey.isSigner) {
        throw new RegisterValidationError(
          "ACCOUNT_SIGNER",
          `${where} (${gotKey.pubkey}) has isSigner=${gotKey.isSigner}, expected ${wantKey.isSigner}`,
        );
      }
      if (gotKey.isWritable !== wantKey.isWritable) {
        throw new RegisterValidationError(
          "ACCOUNT_WRITABLE",
          `${where} (${gotKey.pubkey}) has isWritable=${gotKey.isWritable}, expected ${wantKey.isWritable}`,
        );
      }
    });
    const gotData = Uint8Array.from(got.data);
    if (!bytesEqual(gotData, want.data)) {
      throw new RegisterValidationError(
        "INSTRUCTION_DATA",
        `instruction ${index} (${want.name}) data is ${bytesToHex(gotData)}, expected ${bytesToHex(want.data)}`,
      );
    }
  });

  return expected;
}

function roleOf(meta: PlainAccountMeta): AccountRole {
  if (meta.isSigner) {
    return meta.isWritable ? AccountRole.WRITABLE_SIGNER : AccountRole.READONLY_SIGNER;
  }
  return meta.isWritable ? AccountRole.WRITABLE : AccountRole.READONLY;
}

/** Convert to the instruction shape `@solana/kit` assembles transactions from. */
export function toKitInstruction(instruction: PlainInstruction): Instruction {
  return {
    programAddress: instruction.programId,
    accounts: instruction.keys.map((key) => ({ address: key.pubkey, role: roleOf(key) })),
    data: instruction.data,
  };
}
