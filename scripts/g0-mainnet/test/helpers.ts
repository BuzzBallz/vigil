/** Fixtures and fakes shared by the tests. Nothing here touches the network or a key. */

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import {
  getAddressDecoder,
  getAddressEncoder,
  getCompiledTransactionMessageDecoder,
  getTransactionDecoder,
} from "@solana/kit";
import type { Address } from "@solana/kit";

import { base64ToBytes, hexToBytes } from "../src/bytes.ts";
import { PHOENIX_PROGRAM_ID, SYSTEM_PROGRAM_ID, TRADER_ACCOUNT_SPACE } from "../src/constants.ts";
import type { BuildRegisterResponse } from "../src/phoenix-api.ts";
import { expectedRegisterInstructions } from "../src/register-instructions.ts";
import type { RegistrationParties } from "../src/register-instructions.ts";
import type { AccountInfo } from "../src/rpc.ts";
import { TRADER_ACCOUNT_DISCRIMINANT } from "../src/trader-header.ts";

export function fixturePath(name: string): string {
  return fileURLToPath(new URL(`./fixtures/${name}`, import.meta.url));
}

export function readFixture(name: string): unknown {
  return JSON.parse(readFileSync(fixturePath(name), "utf8")) as unknown;
}

/** Fixed, obviously synthetic addresses: 32 identical bytes each. */
export function syntheticAddress(byte: number): Address {
  return getAddressDecoder().decode(new Uint8Array(32).fill(byte));
}

/** A deep copy that can be tampered with freely. */
export function clone<T>(value: T): T {
  return structuredClone(value);
}

/** The response Phoenix returns for `parties`, in the API's JSON shape. */
export function apiResponseFor(parties: RegistrationParties): BuildRegisterResponse {
  const [register, capabilities] = expectedRegisterInstructions(parties);
  return {
    instructions: [register, capabilities].map((instruction) => ({
      programId: instruction.programId,
      keys: instruction.keys.map((key) => ({ ...key })),
      data: [...instruction.data],
    })),
    traderPda: parties.traderAccount,
    traderOnboarder: capabilities.keys[3]?.pubkey ?? PHOENIX_PROGRAM_ID,
    txFeePayer: parties.feePayer,
    maxPositions: 128,
    includeRegisterTrader: true,
  };
}

export interface HeaderFields {
  readonly key: Address;
  readonly authority: Address;
  readonly positionAuthority?: Address;
  readonly capabilityFlags?: number;
  readonly preferenceBits?: number;
  readonly maxPositions?: number;
  readonly pdaIndex?: number;
  readonly subaccountIndex?: number;
  readonly quoteLotCollateral?: bigint;
}

/**
 * Synthetic trader account data with the given header, for the fakes. The
 * offsets are written here independently of the decoder; `trader-header.test.ts`
 * checks this encoder against a real mainnet account.
 */
export function encodeTraderAccount(
  fields: HeaderFields,
  space = TRADER_ACCOUNT_SPACE,
): Uint8Array {
  const data = new Uint8Array(space);
  const view = new DataView(data.buffer);
  const encoder = getAddressEncoder();
  data.set(TRADER_ACCOUNT_DISCRIMINANT, 0);
  data.set(encoder.encode(fields.key), 24);
  data.set(encoder.encode(fields.authority), 56);
  view.setBigInt64(88, fields.quoteLotCollateral ?? 0n, true);
  view.setUint32(96, fields.capabilityFlags ?? 0x3e, true);
  view.setUint32(112, fields.maxPositions ?? 128, true);
  view.setUint32(116, fields.preferenceBits ?? 2, true);
  data.set(encoder.encode(fields.positionAuthority ?? fields.authority), 120);
  view.setUint8(154, fields.pdaIndex ?? 0);
  view.setUint8(155, fields.subaccountIndex ?? 0);
  return data;
}

export function traderAccountInfo(fields: HeaderFields, lamports = 27_879_040n): AccountInfo {
  return {
    lamports,
    owner: PHOENIX_PROGRAM_ID,
    data: encodeTraderAccount(fields),
    executable: false,
  };
}

export function systemAccountInfo(lamports: bigint): AccountInfo {
  return { lamports, owner: SYSTEM_PROGRAM_ID, data: new Uint8Array(0), executable: false };
}

/** What a base64 wire transaction contains, decoded independently of `src/transaction.ts`. */
export function decodeWire(wire: string): {
  readonly accounts: readonly Address[];
  readonly instructions: readonly {
    readonly program: Address;
    readonly accounts: readonly Address[];
    readonly dataHex: string;
  }[];
  readonly signatureCount: number;
} {
  const transaction = getTransactionDecoder().decode(base64ToBytes(wire));
  const message = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  if (message.version !== 0) {
    throw new Error("test helper: expected a version 0 message");
  }
  const accounts = message.staticAccounts;
  const at = (index: number): Address => {
    const found = accounts[index];
    if (found === undefined) {
      throw new Error(`test helper: account index ${index} out of range`);
    }
    return found;
  };
  return {
    accounts,
    instructions: message.instructions.map((instruction) => ({
      program: at(instruction.programAddressIndex),
      accounts: (instruction.accountIndices ?? []).map(at),
      dataHex: Buffer.from(Uint8Array.from(instruction.data ?? [])).toString("hex"),
    })),
    signatureCount: Object.keys(transaction.signatures).length,
  };
}

export { hexToBytes };
