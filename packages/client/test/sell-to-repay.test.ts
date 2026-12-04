import { address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { ASSOCIATED_TOKEN_PROGRAM_ID } from "../../../scripts/g0-mainnet/src/constants.ts";
import { JUPITER_PROGRAM_ID, checkQuote, parseSwap } from "../src/sell-to-repay.ts";

const owner = address("XvBAnki3iAte8gjqRaYrLvokC65NFNTjZQweUEfMKSM");
const other = address("9Xu3BZn4i5NJ8iujShpUctrVGNcwS4pteWsKXMpNmGjH");
const account = (pubkey: string, isSigner = false): object => ({
  pubkey,
  isSigner,
  isWritable: true,
});
const swapInstruction = {
  programId: JUPITER_PROGRAM_ID,
  accounts: [account(owner, true), account(other)],
  data: "AQID",
};
const createAccount = {
  programId: ASSOCIATED_TOKEN_PROGRAM_ID,
  accounts: [account(owner, true), account(other), account(owner)],
  data: "AQ==",
};
const answer = {
  setupInstructions: [createAccount],
  swapInstruction,
  cleanupInstruction: null,
  addressLookupTableAddresses: [other],
};

describe("parseSwap", () => {
  it("keeps the token account creation, the swap and the tables", () => {
    const swap = parseSwap(answer, owner);
    expect(swap.setup).toHaveLength(1);
    expect(swap.swap.data).toEqual(Uint8Array.of(1, 2, 3));
    expect(swap.lookupTables).toEqual([other]);
  });

  it.each([
    ["another program as the swap", { swapInstruction: { ...swapInstruction, programId: other } }],
    [
      "another signer",
      { swapInstruction: { ...swapInstruction, accounts: [account(other, true)] } },
    ],
    ["a transfer as setup", { setupInstructions: [{ ...createAccount, data: "Ag==" }] }],
    [
      "an account created for someone else",
      {
        setupInstructions: [
          { ...createAccount, accounts: [account(owner, true), account(other), account(other)] },
        ],
      },
    ],
    ["a cleanup", { cleanupInstruction: swapInstruction }],
    ["extra instructions", { otherInstructions: [swapInstruction] }],
  ])("refuses %s", (_, change) => {
    expect(() => parseSwap({ ...answer, ...change }, owner)).toThrow(/swap|setup|signer/);
  });
});

describe("checkQuote", () => {
  const terms = { inputMint: owner, outputMint: other, amount: 5n, slippageBps: 50 };
  const quote = {
    inputMint: owner,
    outputMint: other,
    inAmount: "5",
    swapMode: "ExactIn",
    slippageBps: 50,
    priceImpactPct: "0.001",
    otherAmountThreshold: "100",
  };

  it("returns the guaranteed minimum", () => {
    expect(checkQuote(quote, terms)).toBe(100n);
  });

  it.each([
    { inAmount: "6" },
    { outputMint: owner },
    { slippageBps: 500 },
    { priceImpactPct: "0.02" },
    { otherAmountThreshold: "0" },
  ])("refuses %o", (change) => {
    expect(() => checkQuote({ ...quote, ...change }, terms)).toThrow();
  });
});
