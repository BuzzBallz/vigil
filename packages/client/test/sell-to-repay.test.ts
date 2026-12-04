import { readFileSync } from "node:fs";

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import {
  assertBalanceInstruction,
  assertLamportsInstruction,
  checkSaleValue,
  checkSwapAccounts,
  checkTokenWrites,
  parseSwap,
  reclaimInstructions,
} from "../src/sell-to-repay.ts";
import type { SwapTerms } from "../src/sell-to-repay.ts";

interface RawInstruction {
  programId: string;
  accounts: { pubkey: string; isSigner: boolean; isWritable: boolean }[];
  data: string;
}
interface RawSwap {
  setupInstructions: RawInstruction[];
  swapInstruction: RawInstruction;
  cleanupInstruction?: RawInstruction | null;
  otherInstructions: RawInstruction[];
}

// Real answers of Jupiter's API, recorded on 3 Dec 2026.
const recorded = (name: string): unknown =>
  JSON.parse(
    readFileSync(
      new URL(`../../../scripts/g0-mainnet/test/fixtures/unwind/${name}.json`, import.meta.url),
      "utf8",
    ),
  );
const quote = recorded("quote-tslax-0.06") as { inputMint: string; outputMint: string };
const answer = (): RawSwap => recorded("swap-instructions-tslax-0.06") as RawSwap;
const key = (index: number): Address =>
  address(answer().swapInstruction.accounts[index]?.pubkey ?? "");

const terms: SwapTerms = {
  owner: key(1),
  source: key(2),
  destination: key(3),
  inputMint: address(quote.inputMint),
  outputMint: address(quote.outputMint),
  amount: 6_000_000n,
  slippageBps: 50,
};

const changed = (change: (swap: RawSwap) => void): RawSwap => {
  const swap = answer();
  change(swap);
  return swap;
};

const replaceAccount = (index: number, pubkey: string): RawSwap =>
  changed((swap) => {
    const account = swap.swapInstruction.accounts[index];
    if (account) account.pubkey = pubkey;
  });

describe("parseSwap", () => {
  it("accepts a recorded route and returns its guaranteed minimum", () => {
    const swap = parseSwap(quote, answer(), terms);
    expect(swap.setup).toHaveLength(1);
    expect(swap.minimum).toBeGreaterThan(0n);
  });

  it.each([
    ["another amount than asked", { amount: 5_000_000n }],
    ["another slippage than asked", { slippageBps: 30 }],
    ["shares taken from another account", { source: key(3) }],
    ["USDC paid to another account", { destination: key(2) }],
    ["another owner", { owner: key(2) }],
  ])("refuses %s", (_, change) => {
    expect(() => parseSwap(quote, answer(), { ...terms, ...change })).toThrow();
  });

  it.each([
    ["a second payee", replaceAccount(4, key(2))],
    ["a fee account", replaceAccount(6, key(2))],
    [
      "another program as the swap",
      changed((swap) => {
        swap.swapInstruction.programId = key(2);
      }),
    ],
    [
      "route data that sells more than quoted",
      changed((swap) => {
        const data = Buffer.from(swap.swapInstruction.data, "base64");
        data.writeBigUInt64LE(9_000_000n, data.length - 19);
        swap.swapInstruction.data = data.toString("base64");
      }),
    ],
    [
      "a transfer as setup",
      changed((swap) => {
        const setup = swap.setupInstructions[0];
        if (setup) setup.data = "Ag==";
      }),
    ],
    [
      "an extra account on a setup instruction",
      changed((swap) => {
        swap.setupInstructions[0]?.accounts.push({
          pubkey: key(7),
          isSigner: false,
          isWritable: true,
        });
      }),
    ],
    [
      "extra instructions",
      changed((swap) => {
        swap.otherInstructions = [swap.swapInstruction];
      }),
    ],
  ])("refuses %s", (_, swap) => {
    expect(() => parseSwap(quote, swap, terms)).toThrow();
  });
});

describe("the guarantees of a sale", () => {
  it("refuses a minimum far under the chain's value of the shares", () => {
    expect(() => {
      checkSaleValue(970n, 1_000n);
    }).not.toThrow();
    expect(() => {
      checkSaleValue(969n, 1_000n);
    }).toThrow();
    expect(() => {
      checkSaleValue(1n, 0n);
    }).toThrow();
  });

  it("refuses a transaction that writes another token account of the owner", () => {
    expect(() => {
      checkTokenWrites([{ address: terms.source, owner: terms.owner }], terms);
    }).not.toThrow();
    expect(() => {
      checkTokenWrites([{ address: key(7), owner: terms.owner }], terms);
    }).toThrow();
  });

  it("asserts a balance with a transfer of the account to itself", () => {
    const built = assertBalanceInstruction(
      { account: key(2), mint: key(5), tokenProgram: key(0), decimals: 6, atLeast: 258n },
      key(1),
    );
    expect(built.data).toEqual(Uint8Array.of(12, 2, 1, 0, 0, 0, 0, 0, 0, 6));
    expect(built.accounts?.map((meta) => meta.address)).toEqual([key(2), key(5), key(2), key(1)]);
  });

  it("refuses a swap that names a forbidden account, wherever it does", () => {
    const swap = parseSwap(quote, answer(), terms);
    expect(() => {
      checkSwapAccounts(swap, [terms.inputMint]);
    }).toThrow();
    expect(() => {
      checkSwapAccounts(swap, []);
    }).not.toThrow();
  });

  it("asserts the SOL left with a transfer of the owner to itself", () => {
    const built = assertLamportsInstruction(key(1), 258n);
    expect(built.data).toEqual(Uint8Array.of(2, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0));
    expect(built.accounts?.map((meta) => meta.address)).toEqual([key(1), key(1)]);
  });

  it("revokes the delegate and resets the close authority with the owner's signature", () => {
    const built = reclaimInstructions(key(2), key(7), key(1));
    expect(built.map((instruction) => instruction.data)).toEqual([
      Uint8Array.of(5),
      Uint8Array.of(6, 3, 0),
    ]);
    for (const instruction of built) {
      expect(instruction.accounts?.map((meta) => meta.address)).toEqual([key(2), key(1)]);
    }
  });
});
