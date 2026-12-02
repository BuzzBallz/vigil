/**
 * The compiled transaction is re-checked on its bytes. Each tampering below
 * compiles a transaction that differs from the allowlisted one in exactly one
 * way and must be refused; the untampered one is the positive control.
 */

import {
  AccountRole,
  appendTransactionMessageInstructions,
  blockhash,
  compileTransaction,
  createTransactionMessage,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction, Transaction } from "@solana/kit";
import { describe, expect, it } from "vitest";

import {
  ACTIVE_TRADER_BUFFER,
  GLOBAL_TRADER_INDEX,
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_ONBOARDER,
  PHOENIX_ONBOARDER_PERMISSION,
  PHOENIX_PROGRAM_ID,
  REGISTER_TRADER_DATA_HEX,
  SET_TRADER_CAPABILITIES_DATA_HEX,
  SYSTEM_PROGRAM_ID,
} from "../src/constants.ts";
import { TransactionMismatchError } from "../src/errors.ts";
import { deriveTraderAccount } from "../src/pda.ts";
import { expectedRegisterInstructions, toKitInstruction } from "../src/register-instructions.ts";
import type { RegistrationParties } from "../src/register-instructions.ts";
import {
  assembleRegisterTransaction,
  assertCompiledTransactionIsExpected,
  wireBase64,
} from "../src/transaction.ts";
import { decodeWire, syntheticAddress } from "./helpers.ts";

const authority = syntheticAddress(0x21);
const parties: RegistrationParties = {
  feePayer: syntheticAddress(0x11),
  authority,
  traderAccount: (await deriveTraderAccount(authority)).address,
};
const lifetime = {
  blockhash: "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY",
  lastValidBlockHeight: 454_380_555n,
};
const stranger = syntheticAddress(0x77);

function compile(
  instructions: readonly Instruction[],
  feePayer: Address = parties.feePayer,
  recentBlockhash: string = lifetime.blockhash,
): Transaction {
  return compileTransaction(
    pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayer(feePayer, m),
      (m) =>
        setTransactionMessageLifetimeUsingBlockhash(
          { blockhash: blockhash(recentBlockhash), lastValidBlockHeight: 1n },
          m,
        ),
      (m) => appendTransactionMessageInstructions([...instructions], m),
    ),
  );
}

const good = (): Instruction[] => expectedRegisterInstructions(parties).map(toKitInstruction);

describe("assembleRegisterTransaction", () => {
  const assembled = assembleRegisterTransaction(
    expectedRegisterInstructions(parties),
    parties,
    lifetime,
  );

  it("requires exactly the fee payer and the onboarder to sign, and nobody has signed", () => {
    expect(assembled.transaction.signatures).toEqual({
      [parties.feePayer]: null,
      [PHOENIX_ONBOARDER]: null,
    });
  });

  it("lists the eleven expected accounts, the fee payer first", () => {
    expect(assembled.staticAccounts).toHaveLength(11);
    expect(assembled.staticAccounts[0]).toBe(parties.feePayer);
    expect(assembled.staticAccounts[1]).toBe(PHOENIX_ONBOARDER);
    expect([...assembled.staticAccounts].sort()).toEqual(
      [
        parties.feePayer,
        PHOENIX_ONBOARDER,
        parties.traderAccount,
        PHOENIX_ONBOARDER_PERMISSION,
        GLOBAL_TRADER_INDEX,
        ACTIVE_TRADER_BUFFER,
        PHOENIX_PROGRAM_ID,
        PHOENIX_LOG_AUTHORITY,
        PHOENIX_GLOBAL_CONFIG,
        parties.authority,
        SYSTEM_PROGRAM_ID,
      ].sort(),
    );
  });

  it("encodes to a wire transaction holding the two instructions, byte for byte", () => {
    const wire = decodeWire(wireBase64(assembled.transaction));
    expect(wire.signatureCount).toBe(2);
    expect(wire.instructions).toEqual([
      {
        program: PHOENIX_PROGRAM_ID,
        accounts: [
          PHOENIX_PROGRAM_ID,
          PHOENIX_LOG_AUTHORITY,
          PHOENIX_GLOBAL_CONFIG,
          parties.feePayer,
          parties.authority,
          parties.traderAccount,
          SYSTEM_PROGRAM_ID,
        ],
        dataHex: REGISTER_TRADER_DATA_HEX,
      },
      {
        program: PHOENIX_PROGRAM_ID,
        accounts: [
          PHOENIX_PROGRAM_ID,
          PHOENIX_LOG_AUTHORITY,
          PHOENIX_GLOBAL_CONFIG,
          PHOENIX_ONBOARDER,
          PHOENIX_ONBOARDER_PERMISSION,
          parties.traderAccount,
          GLOBAL_TRADER_INDEX,
          ACTIVE_TRADER_BUFFER,
        ],
        dataHex: SET_TRADER_CAPABILITIES_DATA_HEX,
      },
    ]);
  });

  it("has a stable message hash for the same inputs and another for another blockhash", () => {
    const again = assembleRegisterTransaction(
      expectedRegisterInstructions(parties),
      parties,
      lifetime,
    );
    expect(again.messageSha256).toBe(assembled.messageSha256);
    const other = assembleRegisterTransaction(expectedRegisterInstructions(parties), parties, {
      ...lifetime,
      blockhash: "11111111111111111111111111111111",
    });
    expect(other.messageSha256).not.toBe(assembled.messageSha256);
    expect(assembled.messageSha256).toMatch(/^[0-9a-f]{64}$/);
  });
});

describe("assertCompiledTransactionIsExpected", () => {
  it("accepts the allowlisted transaction", () => {
    expect(() =>
      assertCompiledTransactionIsExpected(compile(good()), parties, lifetime),
    ).not.toThrow();
  });

  const transfer: Instruction = {
    programAddress: SYSTEM_PROGRAM_ID,
    accounts: [
      { address: parties.feePayer, role: AccountRole.WRITABLE_SIGNER },
      { address: stranger, role: AccountRole.WRITABLE },
    ],
    data: Uint8Array.of(2, 0, 0, 0, 0, 202, 154, 59, 0, 0, 0, 0),
  };

  function withAccount(
    instructionIndex: number,
    accountIndex: number,
    replacement: { address: Address; role: AccountRole },
  ): Instruction[] {
    return good().map((instruction, index) =>
      index !== instructionIndex
        ? instruction
        : {
            ...instruction,
            accounts: (instruction.accounts ?? []).map((account, i) =>
              i === accountIndex ? replacement : account,
            ),
          },
    );
  }

  const tamperings: readonly (readonly [string, () => Transaction])[] = [
    [
      "a third instruction: a System transfer from the fee payer",
      () => compile([...good(), transfer]),
    ],
    ["a transfer placed first", () => compile([transfer, ...good()])],
    ["only RegisterTrader", () => compile(good().slice(0, 1))],
    ["the instructions in the other order", () => compile(good().reverse())],
    ["another fee payer", () => compile(good(), stranger)],
    [
      "another blockhash",
      () => compile(good(), parties.feePayer, "11111111111111111111111111111111"),
    ],
    [
      "RegisterTrader on another program",
      () => compile(good().map((ix, i) => (i === 0 ? { ...ix, programAddress: stranger } : ix))),
    ],
    [
      "another authority",
      () => compile(withAccount(0, 4, { address: stranger, role: AccountRole.READONLY })),
    ],
    [
      "the authority writable",
      () => compile(withAccount(0, 4, { address: parties.authority, role: AccountRole.WRITABLE })),
    ],
    [
      "the authority as a third signer",
      () =>
        compile(
          withAccount(0, 4, { address: parties.authority, role: AccountRole.READONLY_SIGNER }),
        ),
    ],
    [
      "another trader account",
      () => compile(withAccount(0, 5, { address: stranger, role: AccountRole.WRITABLE })),
    ],
    [
      "the fee payer inside the onboarder's instruction",
      () => compile(withAccount(1, 4, { address: parties.feePayer, role: AccountRole.WRITABLE })),
    ],
    [
      "the onboarder writable",
      () =>
        compile(
          withAccount(1, 3, { address: PHOENIX_ONBOARDER, role: AccountRole.WRITABLE_SIGNER }),
        ),
    ],
    [
      "another signer in place of the onboarder",
      () => compile(withAccount(1, 3, { address: stranger, role: AccountRole.READONLY_SIGNER })),
    ],
    [
      "RegisterTrader with max_positions 64",
      () =>
        compile(
          good().map((ix, i) =>
            i === 0
              ? { ...ix, data: Uint8Array.from(ix.data ?? [], (b, j) => (j === 8 ? 64 : b)) }
              : ix,
          ),
        ),
    ],
    [
      "another capability list",
      () =>
        compile(
          good().map((ix, i) =>
            i === 1
              ? { ...ix, data: Uint8Array.from(ix.data ?? [], (b, j) => (j === 13 ? 0 : b)) }
              : ix,
          ),
        ),
    ],
  ];

  it.each(tamperings)("refuses %s", (_name, build) => {
    expect(() => assertCompiledTransactionIsExpected(build(), parties, lifetime)).toThrow(
      TransactionMismatchError,
    );
  });

  it("refuses the right transaction checked against other parties", () => {
    expect(() =>
      assertCompiledTransactionIsExpected(
        compile(good()),
        { ...parties, authority: stranger },
        lifetime,
      ),
    ).toThrow(TransactionMismatchError);
  });
});
