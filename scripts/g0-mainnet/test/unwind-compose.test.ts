/**
 * The composition: order, account count, size, and every refusal next to a
 * control that passes. The routes are the public quote service's answers of
 * 3 Dec 2026 for a placeholder wallet; Vigil's accounts are derived for that
 * same wallet on mainnet's addresses. Offline.
 */

import {
  AccountRole,
  appendTransactionMessageInstructions,
  blockhash,
  compileTransaction,
  compressTransactionMessageUsingAddressLookupTables,
  createTransactionMessage,
  getCompiledTransactionMessageDecoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Instruction } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { bytesToHex } from "../src/bytes.ts";
import { MAINNET_USDC_MINT, SPL_TOKEN_2022_PROGRAM_ID } from "../src/constants.ts";
import { accrualBuffer, composeUnwind, measure } from "../src/unwind/compose.ts";
import type { UnwindRequest } from "../src/unwind/compose.ts";
import { UnwindRefusal } from "../src/unwind/errors.ts";
import type { UnwindRefusalCode } from "../src/unwind/errors.ts";
import { DISCRIMINATORS, ROUTE_PROGRAM_ID } from "../src/unwind/ids.ts";
import { deriveAssociatedTokenAddress } from "../src/unwind/keys.ts";
import type { Quote, SwapInstructions } from "../src/unwind/route.ts";
import { syntheticAddress } from "./helpers.ts";
import {
  cannedLookupTable,
  cannedRoute,
  launchRequest,
  LIFETIME,
  PLACEHOLDER_OWNER,
  scene,
} from "./unwind-setup.ts";

const s = await scene();
const base = launchRequest(s);

function refusalOf(request: UnwindRequest): UnwindRefusalCode {
  try {
    composeUnwind(request);
  } catch (error: unknown) {
    if (error instanceof UnwindRefusal) {
      return error.code;
    }
    throw error;
  }
  throw new Error("expected an UnwindRefusal, the composition passed");
}

function withQuote(patch: Partial<Quote>): UnwindRequest {
  return { ...base, quote: { ...base.quote, ...patch } };
}

function withSwap(patch: Partial<SwapInstructions>): UnwindRequest {
  return { ...base, swap: { ...base.swap, ...patch } };
}

function withSwapData(edit: (data: Uint8Array) => Uint8Array): UnwindRequest {
  const data = edit(Uint8Array.from(base.swap.swap.data ?? []));
  return withSwap({ swap: { ...base.swap.swap, data } });
}

describe("the launch's case: 0.06 TSLAx sold, a 10 USDC debt, a full exit", () => {
  const composed = composeUnwind(base);

  it("orders the instructions as the program requires", () => {
    expect(composed.labels).toEqual([
      "ComputeBudget SetComputeUnitLimit(600000)",
      "vigil begin_unwind(6000000)",
      "route setup: create the owner's token account (idempotent)",
      "route route (Whirlpool)",
      "vigil repay(25449294, Wallet)",
      "vigil end_unwind()",
    ]);
    const message = getCompiledTransactionMessageDecoder().decode(
      composed.transaction.messageBytes,
    );
    if (message.version !== 0) {
      throw new Error("expected a version 0 message");
    }
    const programs = message.instructions.map(
      (instruction) => message.staticAccounts[instruction.programAddressIndex],
    );
    expect(programs).toEqual([
      "ComputeBudget111111111111111111111111111111",
      s.network.programId,
      "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL",
      ROUTE_PROGRAM_ID,
      s.network.programId,
      s.network.programId,
    ]);
    expect(bytesToHex(Uint8Array.from(message.instructions[1]?.data ?? [])).slice(0, 16)).toBe(
      DISCRIMINATORS.beginUnwind,
    );
    expect(bytesToHex(Uint8Array.from(message.instructions[5]?.data ?? []))).toBe(
      DISCRIMINATORS.endUnwind,
    );
  });

  it("locks 48 accounts (16 left) and takes 682 bytes (550 left)", () => {
    expect(composed.metrics).toMatchObject({
      lockedAccounts: 48,
      staticAccounts: 9,
      lookedUpAccounts: 39,
      sizeBytes: 682,
      roomAccounts: 16,
      roomBytes: 550,
    });
    expect(composed.metrics.lookupTablesUsed).toEqual([
      s.vigilTable,
      "E28CeoRY3g4RJcHN7LFPMvzCzUSp8Yg6nCFRUJSYkLES",
    ]);
  });

  it("states the terms: the minimum, what is repaid, what stays with the owner", () => {
    // quoted 25,577,180 at 50 bps: floor(25,577,180 × 9,950 / 10,000) = 25,449,294;
    // the quote's threshold is 25,449,295, one atom more (its own rounding).
    expect(base.quote.otherAmountThreshold).toBe(25_449_295n);
    expect(composed.terms).toMatchObject({
      amount: 6_000_000n,
      guaranteedMinimum: 25_449_294n,
      repayRequested: 25_449_294n,
      repaidAtLeast: 10_000_000n,
      debtLeftAtMost: 0n,
      ownerKeepsAtLeast: 15_449_294n,
      priceImpactBps: 5n,
      fullExit: true,
      heldAfter: [],
    });
  });

  it("is what makes Vigil's lookup table necessary: without it, 1,547 bytes", () => {
    const route = cannedLookupTable("E28C");
    const message = pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayer(s.keys.owner, m),
      (m) =>
        setTransactionMessageLifetimeUsingBlockhash(
          {
            blockhash: blockhash(LIFETIME.blockhash),
            lastValidBlockHeight: LIFETIME.lastValidBlockHeight,
          },
          m,
        ),
      (m) => appendTransactionMessageInstructions(composed.instructions, m),
    );
    const without = measure(
      compileTransaction(
        compressTransactionMessageUsingAddressLookupTables(message, {
          [route.address]: [...route.addresses],
        }),
      ),
    );
    expect(without.sizeBytes).toBe(1547);
    expect(without.lockedAccounts).toBe(48);
  });

  it("the route sells from the owner's associated account and pays into the owner's USDC account", async () => {
    expect(s.position.ownerAccount).toBe(
      await deriveAssociatedTokenAddress(
        PLACEHOLDER_OWNER,
        s.position.mint,
        SPL_TOKEN_2022_PROGRAM_ID,
      ),
    );
    const swapAccounts = (base.swap.swap.accounts ?? []).map((meta) => meta.address);
    expect(swapAccounts).toContain(s.position.ownerAccount);
    expect(swapAccounts).toContain(s.ownerUsdc);
  });
});

describe("other shapes that pass", () => {
  it("a partial sale keeps the position's pair in end_unwind", () => {
    const composed = composeUnwind(launchRequest(s, {}, 12_000_000n));
    expect(composed.terms.fullExit).toBe(false);
    expect(composed.terms.heldAfter).toEqual([{ asset: s.position.asset, mint: s.position.mint }]);
    const end = composed.instructions.at(-1);
    expect(end?.accounts).toHaveLength(12);
    expect(composed.metrics.lockedAccounts).toBe(48);
  });

  it("a larger sale through one Raydium-type hop (2.4 TSLAx, maxAccounts=29): 52 accounts, 690 bytes", () => {
    const route = cannedRoute("2.4-max29");
    const table = cannedLookupTable("BK82");
    const composed = composeUnwind(
      launchRequest(
        s,
        {
          quote: route.quote,
          swap: route.swap,
          amount: 240_000_000n,
          debt: 500_000_000n,
          lookupTables: { [s.vigilTable]: s.vigilTableAddresses, [table.address]: table.addresses },
        },
        240_000_000n,
      ),
    );
    expect(composed.metrics).toMatchObject({ lockedAccounts: 52, sizeBytes: 690 });
    expect(composed.terms.priceImpactBps).toBe(13n);
  });

  it("a priority fee adds SetComputeUnitPrice, still first", () => {
    const composed = composeUnwind({ ...base, computeUnitPriceMicroLamports: 1_000n });
    expect(composed.labels.slice(0, 3)).toEqual([
      "ComputeBudget SetComputeUnitLimit(600000)",
      "ComputeBudget SetComputeUnitPrice(1000)",
      "vigil begin_unwind(6000000)",
    ]);
  });
});

describe("refusals, each next to a control that passes", () => {
  it("NO_DEBT", () => {
    expect(refusalOf({ ...base, debt: 0n })).toBe("NO_DEBT");
    expect(() => composeUnwind({ ...base, debt: 1n })).not.toThrow();
  });

  it("AMOUNT_ZERO", () => {
    expect(refusalOf({ ...base, amount: 0n })).toBe("AMOUNT_ZERO");
  });

  it("POSITION_NOT_HELD and AMOUNT_ABOVE_POSITION", () => {
    expect(
      refusalOf({
        ...base,
        held: [{ asset: s.position.asset, mint: syntheticAddress(9), amount: 6_000_000n }],
      }),
    ).toBe("POSITION_NOT_HELD");
    expect(refusalOf(launchRequest(s, {}, 5_999_999n))).toBe("AMOUNT_ABOVE_POSITION");
    expect(() => composeUnwind(launchRequest(s, {}, 6_000_000n))).not.toThrow();
  });

  it("INPUT_MINT, OUTPUT_MINT, SWAP_MODE", () => {
    expect(refusalOf(withQuote({ inputMint: syntheticAddress(9) }))).toBe("INPUT_MINT");
    expect(refusalOf(withQuote({ outputMint: syntheticAddress(9) }))).toBe("OUTPUT_MINT");
    expect(
      refusalOf({ ...base, network: { ...base.network, usdcMint: syntheticAddress(9) } }),
    ).toBe("OUTPUT_MINT");
    expect(refusalOf(withQuote({ swapMode: "ExactOut" }))).toBe("SWAP_MODE");
    expect(base.quote.outputMint).toBe(MAINNET_USDC_MINT);
  });

  it("AMOUNT_MISMATCH: the quote, then the instruction itself, sell another amount", () => {
    expect(refusalOf(launchRequest(s, { amount: 5_000_000n }, 6_000_000n))).toBe("AMOUNT_MISMATCH");
    // Quote and request agree on 5,000,000, but the instruction's data still sells 6,000,000.
    expect(
      refusalOf({
        ...launchRequest(s, { amount: 5_000_000n }, 6_000_000n),
        quote: { ...base.quote, inAmount: 5_000_000n },
      }),
    ).toBe("AMOUNT_MISMATCH");
  });

  it("ROUTE_PROGRAM and ROUTE_INSTRUCTION", () => {
    expect(
      refusalOf(withSwap({ swap: { ...base.swap.swap, programAddress: syntheticAddress(9) } })),
    ).toBe("ROUTE_PROGRAM");
    expect(
      refusalOf(
        withSwapData((data) => {
          data[0] = (data[0] ?? 0) ^ 0xff;
          return data;
        }),
      ),
    ).toBe("ROUTE_INSTRUCTION");
  });

  it("ROUTE_TERMS: the instruction's out amount, slippage or fee disagree with the quote", () => {
    expect(refusalOf(withQuote({ outAmount: base.quote.outAmount + 1n }))).toBe("ROUTE_TERMS");
    // Data says 51 bps, the quote 50 (and the cap allows both).
    expect(
      refusalOf(
        withSwapData((data) => {
          new DataView(data.buffer).setUint16(data.length - 3, 51, true);
          return data;
        }),
      ),
    ).toBe("ROUTE_TERMS");
    expect(refusalOf(withQuote({ platformFeeBps: 10 }))).toBe("ROUTE_TERMS");
  });

  it("ROUTE_ACCOUNTS: the swap must take from the account begin_unwind fills and pay where repay takes", () => {
    expect(refusalOf({ ...base, ownerUsdc: syntheticAddress(9) })).toBe("ROUTE_ACCOUNTS");
    expect(
      refusalOf({ ...base, position: { ...base.position, ownerAccount: syntheticAddress(9) } }),
    ).toBe("ROUTE_ACCOUNTS");
  });

  it("ROUTE_SIGNER: only the owner signs", () => {
    const accounts = [
      ...(base.swap.swap.accounts ?? []),
      { address: syntheticAddress(9), role: AccountRole.READONLY_SIGNER },
    ];
    expect(refusalOf(withSwap({ swap: { ...base.swap.swap, accounts } }))).toBe("ROUTE_SIGNER");
  });

  it("FOREIGN_INSTRUCTION: cleanup, other, token ledger, a foreign setup, the Vigil program", () => {
    const stray: Instruction = {
      programAddress: syntheticAddress(9),
      accounts: [],
      data: new Uint8Array(1),
    };
    expect(refusalOf(withSwap({ cleanup: stray }))).toBe("FOREIGN_INSTRUCTION");
    expect(refusalOf(withSwap({ other: [stray] }))).toBe("FOREIGN_INSTRUCTION");
    expect(refusalOf(withSwap({ tokenLedger: stray }))).toBe("FOREIGN_INSTRUCTION");
    expect(refusalOf(withSwap({ setup: [stray] }))).toBe("FOREIGN_INSTRUCTION");
    expect(refusalOf(withSwap({ computeBudget: [stray] }))).toBe("FOREIGN_INSTRUCTION");
    expect(
      refusalOf(withSwap({ setup: [{ ...stray, programAddress: s.network.programId }] })),
    ).toBe("FOREIGN_INSTRUCTION");
    // The real two-hop answer for 2.4 TSLAx creates an account of an intermediate mint.
    const unbounded = cannedRoute("2.4-unbounded");
    expect(
      refusalOf(
        launchRequest(
          s,
          {
            quote: unbounded.quote,
            swap: unbounded.swap,
            amount: 240_000_000n,
            debt: 500_000_000n,
          },
          240_000_000n,
        ),
      ),
    ).toBe("FOREIGN_INSTRUCTION");
  });

  it("SLIPPAGE_ABOVE_CAP at 49 bps, passes at 50", () => {
    expect(refusalOf({ ...base, caps: { ...base.caps, maxSlippageBps: 49 } })).toBe(
      "SLIPPAGE_ABOVE_CAP",
    );
    expect(() =>
      composeUnwind({ ...base, caps: { ...base.caps, maxSlippageBps: 50 } }),
    ).not.toThrow();
  });

  it("PRICE_IMPACT_ABOVE_CAP at 4 bps, passes at 5", () => {
    expect(refusalOf({ ...base, caps: { ...base.caps, maxPriceImpactBps: 4 } })).toBe(
      "PRICE_IMPACT_ABOVE_CAP",
    );
    expect(() =>
      composeUnwind({ ...base, caps: { ...base.caps, maxPriceImpactBps: 5 } }),
    ).not.toThrow();
  });

  it("FULL_EXIT_NOT_COVERED when the minimum does not cover the debt and its accrual margin", () => {
    const minimum = 25_449_294n;
    const coverable = minimum - accrualBuffer(minimum);
    expect(refusalOf({ ...base, debt: minimum })).toBe("FULL_EXIT_NOT_COVERED");
    expect(() => composeUnwind({ ...base, debt: coverable - 1n })).not.toThrow();
    // A partial sale with the same debt is not refused: what is left backs the rest.
    expect(() => composeUnwind(launchRequest(s, { debt: minimum }, 12_000_000n))).not.toThrow();
  });

  it("REPAY_NOT_COVERED when the route guarantees nothing", () => {
    expect(refusalOf(withQuote({ otherAmountThreshold: 0n }))).toBe("REPAY_NOT_COVERED");
  });

  it("LOOKUP_TABLE_UNKNOWN and LOOKUP_TABLE_INCOMPLETE", () => {
    const route = cannedLookupTable("E28C");
    expect(refusalOf({ ...base, lookupTables: { [route.address]: route.addresses } })).toBe(
      "LOOKUP_TABLE_UNKNOWN",
    );
    expect(refusalOf({ ...base, lookupTables: { [s.vigilTable]: s.vigilTableAddresses } })).toBe(
      "LOOKUP_TABLE_UNKNOWN",
    );
    expect(
      refusalOf({
        ...base,
        lookupTables: {
          [s.vigilTable]: s.vigilTableAddresses.filter((a) => a !== s.keys.marginAccount),
          [route.address]: route.addresses,
        },
      }),
    ).toBe("LOOKUP_TABLE_INCOMPLETE");
  });

  it("TOO_MANY_ACCOUNTS: the real four-hop route for 2.4 TSLAx locks more than 64", () => {
    const unbounded = cannedRoute("2.4-unbounded");
    const tables = Object.fromEntries(unbounded.swap.lookupTables.map((t) => [t, []]));
    const request = launchRequest(
      s,
      {
        quote: unbounded.quote,
        // Its intermediate-mint setup is dropped so that the count is what refuses.
        swap: { ...unbounded.swap, setup: unbounded.swap.setup.slice(0, 1) },
        amount: 240_000_000n,
        debt: 500_000_000n,
        caps: { maxSlippageBps: 100, maxPriceImpactBps: 50 },
        lookupTables: { [s.vigilTable]: s.vigilTableAddresses, ...tables },
      },
      240_000_000n,
    );
    expect(refusalOf(request)).toBe("TOO_MANY_ACCOUNTS");
    expect(() => composeUnwind(request)).toThrow(/would lock 78 accounts/);
  });

  it("TOO_LARGE: 600 more bytes of route data, the terms still readable", () => {
    const padded = withSwapData((data) => {
      const out = new Uint8Array(data.length + 600);
      out.set(data.subarray(0, 12), 0);
      out.set(data.subarray(12), 612);
      return out;
    });
    expect(refusalOf(padded)).toBe("TOO_LARGE");
    const fits = withSwapData((data) => {
      const out = new Uint8Array(data.length + 500);
      out.set(data.subarray(0, 12), 0);
      out.set(data.subarray(12), 512);
      return out;
    });
    expect(composeUnwind(fits).metrics.sizeBytes).toBe(1183);
  });

  it("COMPUTE_LIMIT outside 1..1,400,000", () => {
    expect(refusalOf({ ...base, computeUnitLimit: 0 })).toBe("COMPUTE_LIMIT");
    expect(refusalOf({ ...base, computeUnitLimit: 1_400_001 })).toBe("COMPUTE_LIMIT");
    expect(() => composeUnwind({ ...base, computeUnitLimit: 1_400_000 })).not.toThrow();
  });
});
