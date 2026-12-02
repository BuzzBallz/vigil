/**
 * The cost and state assertions, on a real `simulateTransaction` answer
 * recorded from mainnet (read-only, signature verification off, a funded
 * system account standing in as fee payer) and on tampered copies of it.
 */

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { describe, expect, it } from "vitest";
import { z } from "zod";

import {
  ABSOLUTE_MAX_DEBIT_LAMPORTS,
  COST_MARGIN_LAMPORTS,
  EXPECTED_FEE_LAMPORTS,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  SYSTEM_PROGRAM_ID,
} from "../src/constants.ts";
import { AccountStateError, CostAssertionError, SimulationError } from "../src/errors.ts";
import { createSilentLogger } from "../src/logger.ts";
import type { RegistrationParties } from "../src/register-instructions.ts";
import { createSolanaRpc } from "../src/rpc.ts";
import type { SimulationResult } from "../src/rpc.ts";
import {
  assertFeePayerDebit,
  classifyFeePayer,
  costBounds,
  evaluateSimulation,
  programsInvokedInLogs,
} from "../src/simulation.ts";
import type { SimulationInput } from "../src/simulation.ts";
import {
  encodeTraderAccount,
  readFixture,
  syntheticAddress,
  systemAccountInfo,
} from "./helpers.ts";

const fixtureSchema = z.object({
  parties: z.object({ feePayer: z.string(), authority: z.string(), traderAccount: z.string() }),
  staticAccounts: z.array(z.string()),
  feePayerLamportsBefore: z.string(),
  rentLamports: z.string(),
  rpcResponse: z.unknown(),
});
const fixture = fixtureSchema.parse(readFixture("simulation-register-mainnet.json"));
const parties: RegistrationParties = {
  feePayer: address(fixture.parties.feePayer),
  authority: address(fixture.parties.authority),
  traderAccount: address(fixture.parties.traderAccount),
};
const staticAccounts = fixture.staticAccounts.map((account) => address(account));
const rent = BigInt(fixture.rentLamports);
const bounds = costBounds(rent);

/** Parse the recorded JSON-RPC answer with the real client, through a fake transport. */
async function parseRecorded(): Promise<SimulationResult> {
  const rpc = createSolanaRpc({
    url: "https://rpc.invalid",
    logger: createSilentLogger(),
    fetch: () => Promise.resolve(Response.json(fixture.rpcResponse)),
  });
  return rpc.simulateTransaction("AA==", [parties.feePayer, parties.traderAccount]);
}

const recorded = await parseRecorded();

function input(
  simulation: SimulationResult,
  overrides: Partial<SimulationInput> = {},
): SimulationInput {
  return {
    simulation,
    staticAccounts,
    parties,
    feePayerLamportsBefore: BigInt(fixture.feePayerLamportsBefore),
    bounds,
    feePayerTokenAccounts: [],
    ...overrides,
  };
}

/** A mutable copy of the recorded result. */
type Mutable<T> = { -readonly [K in keyof T]: T[K] };
function tampered(change: (simulation: Mutable<SimulationResult>) => void): SimulationResult {
  const copy: Mutable<SimulationResult> = {
    ...recorded,
    logs: [...recorded.logs],
    accounts: recorded.accounts.map((account) =>
      account === null ? null : { ...account, data: Uint8Array.from(account.data) },
    ),
    preBalances: recorded.preBalances === undefined ? undefined : [...recorded.preBalances],
    postBalances: recorded.postBalances === undefined ? undefined : [...recorded.postBalances],
    innerPrograms: recorded.innerPrograms === undefined ? undefined : [...recorded.innerPrograms],
  };
  change(copy);
  return copy;
}

describe("the recorded mainnet simulation", () => {
  it("is parsed by the RPC client with everything a recent node returns", () => {
    expect(recorded.err).toBeNull();
    expect(recorded.fee).toBe(10_000n);
    expect(recorded.preBalances).toHaveLength(11);
    expect(recorded.postBalances).toHaveLength(11);
    expect(recorded.tokenBalanceEntries).toBe(0);
    expect(recorded.loadedAddressCount).toBe(0);
    expect(recorded.accounts).toHaveLength(2);
    expect(new Set(recorded.innerPrograms)).toEqual(
      new Set([PHOENIX_PROGRAM_ID, SYSTEM_PROGRAM_ID]),
    );
  });

  it("passes every assertion: debit = rent + fee exactly", () => {
    const report = evaluateSimulation(input(recorded));
    expect(report.feePayerDebit).toBe(rent + EXPECTED_FEE_LAMPORTS);
    expect(report.feePayerDebit).toBe(27_889_040n);
    expect(report.reportedFee).toBe(EXPECTED_FEE_LAMPORTS);
    expect(report.balanceSource).toBe("simulation pre/post balances");
    expect(report.allBalancesChecked).toBe(true);
    expect(report.traderLamports).toBe(rent);
    expect(report.traderDataLength).toBe(5360);
    expect(report.traderHeader.authority).toBe(parties.authority);
    expect(report.traderHeader.key).toBe(parties.traderAccount);
    expect(report.traderHeader.capabilityFlags).toBe(0x3e);
    expect(report.traderHeader.preferenceBits).toBe(2);
    expect(report.traderHeader.maxPositions).toBe(128);
    expect([...report.programsInvoked].sort()).toEqual(
      [SYSTEM_PROGRAM_ID, PHOENIX_PROGRAM_ID].sort(),
    );
  });

  it("passes on a node that returns no balances, from the two account reads", () => {
    const older = tampered((s) => {
      s.preBalances = undefined;
      s.postBalances = undefined;
      s.fee = undefined;
      s.tokenBalanceEntries = undefined;
      s.innerPrograms = undefined;
      s.loadedAddressCount = undefined;
    });
    const report = evaluateSimulation(input(older));
    expect(report.feePayerDebit).toBe(27_889_040n);
    expect(report.balanceSource).toBe("account read before + simulated account");
    expect(report.allBalancesChecked).toBe(false);
  });
});

describe("evaluateSimulation refuses", () => {
  const feePayerIndex = staticAccounts.indexOf(parties.feePayer);
  const traderIndex = staticAccounts.indexOf(parties.traderAccount);
  const bystanderIndex = staticAccounts.indexOf(
    address("HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK"),
  );

  it("has the indexes the tamperings rely on", () => {
    expect(feePayerIndex).toBe(0);
    expect(traderIndex).toBeGreaterThan(1);
    expect(bystanderIndex).toBeGreaterThan(1);
  });

  const setFeePayerAfter = (s: Mutable<SimulationResult>, lamports: bigint): void => {
    const [feePayer, trader] = s.accounts;
    if (feePayer == null || trader == null || s.postBalances === undefined) {
      throw new Error("test: unexpected fixture");
    }
    s.accounts = [{ ...feePayer, lamports }, trader];
    s.postBalances = s.postBalances.map((balance, index) => (index === 0 ? lamports : balance));
  };
  const before = BigInt(fixture.feePayerLamportsBefore);

  it("a failed simulation, with its logs", () => {
    const failed = tampered((s) => {
      s.err = { InstructionError: [0, { Custom: 1 }] };
    });
    let thrown: unknown;
    try {
      evaluateSimulation(input(failed));
    } catch (error: unknown) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(SimulationError);
    expect((thrown as SimulationError).logs).toEqual(recorded.logs);
    expect((thrown as SimulationError).message).toContain("Custom");
  });

  it.each([
    [
      "one lamport more than rent + fee + margin",
      rent + EXPECTED_FEE_LAMPORTS + COST_MARGIN_LAMPORTS + 1n,
    ],
    ["one lamport less than rent + fee", rent + EXPECTED_FEE_LAMPORTS - 1n],
    ["the rent only: the fee is missing", rent],
    ["1 SOL", 1_000_000_000n],
    ["nothing", 0n],
  ])("a fee payer debit of %s", (_name, debit) => {
    const changed = tampered((s) => {
      setFeePayerAfter(s, before - debit);
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(CostAssertionError);
  });

  it.each([
    ["exactly rent + fee", rent + EXPECTED_FEE_LAMPORTS],
    ["exactly rent + fee + margin", rent + EXPECTED_FEE_LAMPORTS + COST_MARGIN_LAMPORTS],
  ])("accepts a fee payer debit of %s (control)", (_name, debit) => {
    const changed = tampered((s) => {
      setFeePayerAfter(s, before - debit);
    });
    expect(evaluateSimulation(input(changed)).feePayerDebit).toBe(debit);
  });

  it("lamports moving on an account that is neither the fee payer nor the trader", () => {
    const changed = tampered((s) => {
      s.postBalances = s.postBalances?.map((balance, index) =>
        index === bystanderIndex ? balance + 1n : balance,
      );
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/moves 1 lamports/);
  });

  it("a trader account that was already funded", () => {
    const changed = tampered((s) => {
      s.preBalances = s.preBalances?.map((balance, index) =>
        index === traderIndex ? 5n : balance,
      );
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(CostAssertionError);
  });

  it("balances that do not cover every account", () => {
    const changed = tampered((s) => {
      s.preBalances = s.preBalances?.slice(1);
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(SimulationError);
  });

  it("a fee payer balance that disagrees between the two views", () => {
    const changed = tampered((s) => {
      const [feePayer, trader] = s.accounts;
      if (feePayer == null || trader == null) {
        throw new Error("test: unexpected fixture");
      }
      s.accounts = [{ ...feePayer, lamports: feePayer.lamports + 1n }, trader];
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(SimulationError);
  });

  it("a token account of the fee payer among the transaction's accounts", () => {
    const tokenAccount = staticAccounts[bystanderIndex] as Address;
    expect(() =>
      evaluateSimulation(input(recorded, { feePayerTokenAccounts: [tokenAccount] })),
    ).toThrow(/names token accounts of the fee payer/);
  });

  it("accepts token accounts of the fee payer that are not in the transaction (control)", () => {
    const elsewhere = [syntheticAddress(0x41), syntheticAddress(0x42)];
    const report = evaluateSimulation(input(recorded, { feePayerTokenAccounts: elsewhere }));
    expect(report.feePayerTokenAccountCount).toBe(2);
  });

  it("any token balance entry", () => {
    const changed = tampered((s) => {
      s.tokenBalanceEntries = 1;
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/token balances/);
  });

  it("a token program among the inner instructions", () => {
    const changed = tampered((s) => {
      s.innerPrograms = [...(s.innerPrograms ?? []), SPL_TOKEN_PROGRAM_ID];
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/programs other than Phoenix/);
  });

  it("a foreign program in the logs only", () => {
    const changed = tampered((s) => {
      s.logs = [...s.logs, `Program ${SPL_TOKEN_PROGRAM_ID} invoke [2]`];
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/programs other than Phoenix/);
  });

  it("an inner program given as an account index resolves through the message", () => {
    const allowed = tampered((s) => {
      s.innerPrograms = [staticAccounts.indexOf(PHOENIX_PROGRAM_ID)];
    });
    expect(() => evaluateSimulation(input(allowed))).not.toThrow();
    const foreign = tampered((s) => {
      s.innerPrograms = [bystanderIndex];
    });
    expect(() => evaluateSimulation(input(foreign))).toThrow(CostAssertionError);
    const outOfRange = tampered((s) => {
      s.innerPrograms = [99];
    });
    expect(() => evaluateSimulation(input(outOfRange))).toThrow(SimulationError);
  });

  it("accounts loaded from a lookup table", () => {
    const changed = tampered((s) => {
      s.loadedAddressCount = 1;
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/lookup table/);
  });

  it("a missing trader account in the answer", () => {
    const changed = tampered((s) => {
      s.accounts = [s.accounts[0] ?? null, null];
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(SimulationError);
  });

  const setTrader = (
    s: Mutable<SimulationResult>,
    change: (
      trader: NonNullable<SimulationResult["accounts"][number]>,
    ) => NonNullable<SimulationResult["accounts"][number]>,
  ): void => {
    const [feePayer, trader] = s.accounts;
    if (feePayer == null || trader == null) {
      throw new Error("test: unexpected fixture");
    }
    s.accounts = [feePayer, change(trader)];
  };

  it.each<[string, Parameters<typeof encodeTraderAccount>[0], RegExp]>([
    [
      "not activated",
      { key: parties.traderAccount, authority: parties.authority, capabilityFlags: 0x6 },
      /not activated/,
    ],
    [
      "for another authority",
      { key: parties.traderAccount, authority: syntheticAddress(0x77) },
      /authority is/,
    ],
    [
      "with the swap gate open",
      { key: parties.traderAccount, authority: parties.authority, preferenceBits: 0 },
      /preference bit 1/,
    ],
    [
      "with 32 positions",
      { key: parties.traderAccount, authority: parties.authority, maxPositions: 32 },
      /we registered 128/,
    ],
    [
      "already delegated",
      {
        key: parties.traderAccount,
        authority: parties.authority,
        positionAuthority: syntheticAddress(0x77),
      },
      /position authority is already set/,
    ],
  ])("a resulting trader account %s", (_name, fields, message) => {
    const changed = tampered((s) => {
      setTrader(s, (trader) => ({ ...trader, data: encodeTraderAccount(fields) }));
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(message);
  });

  it("accepts the same account rebuilt by the test encoder (control)", () => {
    const changed = tampered((s) => {
      setTrader(s, (trader) => ({
        ...trader,
        data: encodeTraderAccount({ key: parties.traderAccount, authority: parties.authority }),
      }));
    });
    expect(() => evaluateSimulation(input(changed))).not.toThrow();
  });

  it("a resulting trader account owned by another program", () => {
    const changed = tampered((s) => {
      setTrader(s, (trader) => ({ ...trader, owner: SYSTEM_PROGRAM_ID }));
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/is owned by/);
  });

  it("a resulting trader account of another size", () => {
    const changed = tampered((s) => {
      setTrader(s, (trader) => ({ ...trader, data: trader.data.subarray(0, 1520) }));
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/1520 bytes/);
  });

  it("a fee payer that stops being a system wallet", () => {
    const changed = tampered((s) => {
      const [feePayer, trader] = s.accounts;
      if (feePayer == null || trader == null) {
        throw new Error("test: unexpected fixture");
      }
      s.accounts = [{ ...feePayer, owner: PHOENIX_PROGRAM_ID }, trader];
    });
    expect(() => evaluateSimulation(input(changed))).toThrow(/fee payer is owned by/);
  });
});

describe("costBounds and assertFeePayerDebit", () => {
  it("is rent + fee, with a 10,000-lamport margin", () => {
    expect(bounds).toEqual({
      rentLamports: 27_879_040n,
      feeLamports: 10_000n,
      marginLamports: 10_000n,
      minimumDebit: 27_889_040n,
      maximumDebit: 27_899_040n,
    });
  });

  it("refuses a rent that would exceed the hard ceiling", () => {
    expect(() => costBounds(ABSOLUTE_MAX_DEBIT_LAMPORTS)).toThrow(CostAssertionError);
    // The rent before the 2026 reduction still fits.
    expect(() => costBounds(38_196_480n)).not.toThrow();
  });

  it("checks both ends of the range", () => {
    expect(() => {
      assertFeePayerDebit(bounds.minimumDebit, bounds);
    }).not.toThrow();
    expect(() => {
      assertFeePayerDebit(bounds.maximumDebit, bounds);
    }).not.toThrow();
    expect(() => {
      assertFeePayerDebit(bounds.minimumDebit - 1n, bounds);
    }).toThrow(CostAssertionError);
    expect(() => {
      assertFeePayerDebit(bounds.maximumDebit + 1n, bounds);
    }).toThrow(CostAssertionError);
  });
});

describe("classifyFeePayer", () => {
  const payer = syntheticAddress(0x11);

  it("no account: unfunded", () => {
    expect(classifyFeePayer(null, payer, bounds)).toEqual({
      kind: "unfunded",
      lamports: 0n,
      required: bounds.maximumDebit,
    });
  });

  it("one lamport short: unfunded", () => {
    expect(classifyFeePayer(systemAccountInfo(bounds.maximumDebit - 1n), payer, bounds).kind).toBe(
      "unfunded",
    );
  });

  it("exactly enough: funded", () => {
    expect(classifyFeePayer(systemAccountInfo(bounds.maximumDebit), payer, bounds)).toEqual({
      kind: "funded",
      lamports: bounds.maximumDebit,
    });
  });

  it("refuses a fee payer that is not a plain system wallet", () => {
    expect(() =>
      classifyFeePayer(
        { ...systemAccountInfo(10n ** 9n), owner: SPL_TOKEN_PROGRAM_ID, data: new Uint8Array(165) },
        payer,
        bounds,
      ),
    ).toThrow(AccountStateError);
  });
});

describe("programsInvokedInLogs", () => {
  it("lists each program once, at any depth", () => {
    expect(programsInvokedInLogs(recorded.logs).sort()).toEqual(
      [PHOENIX_PROGRAM_ID, SYSTEM_PROGRAM_ID].sort(),
    );
  });

  it("ignores log text that only mentions a program", () => {
    expect(programsInvokedInLogs([`Program log: ${SPL_TOKEN_PROGRAM_ID} invoke [1]`])).toEqual([]);
  });
});
