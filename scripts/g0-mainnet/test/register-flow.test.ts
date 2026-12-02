/**
 * The whole registration sequence against an in-memory chain and an
 * in-memory Phoenix API.
 *
 * Nothing is signed: the signer is a stub that returns the unsigned wire
 * transaction and a made-up signature string. No key exists in these tests.
 */

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";
import { describe, expect, it } from "vitest";

import {
  ABSOLUTE_MAX_DEBIT_LAMPORTS,
  EXPECTED_FEE_LAMPORTS,
  MAINNET_USDC_MINT,
  PHOENIX_ONBOARDER,
  PHOENIX_PROGRAM_ID,
  REGISTER_TRADER_DATA_HEX,
  SYSTEM_PROGRAM_ID,
} from "../src/constants.ts";
import { HttpError, NetworkError } from "../src/errors.ts";
import type { FeePayerSigner } from "../src/keypair.ts";
import { createSilentLogger } from "../src/logger.ts";
import { deriveAddresses } from "../src/pda.ts";
import type { DerivedAddresses } from "../src/pda.ts";
import type {
  BuildRegisterResponse,
  PhoenixApi,
  SendRegisterResponse,
} from "../src/phoenix-api.ts";
import type { Receipt } from "../src/receipt.ts";
import { runRegister } from "../src/register-flow.ts";
import type { RegisterOutcome } from "../src/register-flow.ts";
import type {
  AccountInfo,
  ConfirmedTransaction,
  SignatureStatus,
  SimulationResult,
  SolanaRpc,
} from "../src/rpc.ts";
import { wireBase64 } from "../src/transaction.ts";
import {
  apiResponseFor,
  clone,
  decodeWire,
  syntheticAddress,
  systemAccountInfo,
  traderAccountInfo,
} from "./helpers.ts";
import type { HeaderFields } from "./helpers.ts";

const RENT = 27_879_040n;
const PROGRAM_ID = address("BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY");
const OWNER = syntheticAddress(0x11);
const derived: DerivedAddresses = await deriveAddresses(PROGRAM_ID, MAINNET_USDC_MINT, OWNER);
const TRADE = { authority: derived.tradeAuthority.address, trader: derived.tradeTrader.address };
const HEDGE = { authority: derived.hedgeAuthority.address, trader: derived.hedgeTrader.address };

interface WorldOptions {
  readonly feePayerLamports?: bigint;
  /** Accounts that exist before the run. */
  readonly accounts?: ReadonlyMap<Address, AccountInfo>;
  /** Change what `build-register-ixs` answers. */
  readonly tamperBuild?: (response: BuildRegisterResponse, authority: Address) => void;
  /** Change what the simulation answers. */
  readonly tamperSimulation?: (simulation: SimulationResult) => SimulationResult;
  /** What `send-register-ixs` does for the n-th send (0-based). Default: lands the transaction. */
  readonly onSend?: (index: number) => "land" | "land-then-throw-network" | Error;
  /** Header the chain writes for a landed registration. Default: what Phoenix writes. */
  readonly landedHeader?: (fields: HeaderFields) => HeaderFields;
  readonly failReceipt?: boolean;
}

interface World {
  readonly rpc: SolanaRpc;
  readonly api: PhoenixApi;
  readonly lines: string[];
  readonly receipts: Receipt[];
  readonly events: string[];
  readonly signer: { loads: number; signs: number };
  run(send: boolean, feePayer?: Address): Promise<RegisterOutcome>;
}

function createWorld(options: WorldOptions = {}): World {
  const accounts = new Map<Address, AccountInfo>(options.accounts ?? []);
  accounts.set(OWNER, systemAccountInfo(options.feePayerLamports ?? 100_000_000n));
  const signatures = new Map<string, SignatureStatus>();
  const transactions = new Map<string, ConfirmedTransaction>();
  const lines: string[] = [];
  const receipts: Receipt[] = [];
  const events: string[] = [];
  const signer = { loads: 0, signs: 0 };
  let slot = 1000;
  let blockHeight = 500n;
  let sends = 0;
  let time = Date.parse("2026-12-02T00:00:00Z");

  const partiesOf = (wire: string): { feePayer: Address; authority: Address; trader: Address } => {
    const decoded = decodeWire(wire);
    const register = decoded.instructions[0];
    const [feePayer, authority, trader] = [
      register?.accounts[3],
      register?.accounts[4],
      register?.accounts[5],
    ];
    if (feePayer === undefined || authority === undefined || trader === undefined) {
      throw new Error("test world: the transaction is not a registration");
    }
    return { feePayer, authority, trader };
  };

  const land = (wire: string, signature: string): void => {
    const { feePayer, authority, trader } = partiesOf(wire);
    const before = accounts.get(feePayer)?.lamports ?? 0n;
    const cost = RENT + EXPECTED_FEE_LAMPORTS;
    accounts.set(feePayer, systemAccountInfo(before - cost));
    const fields: HeaderFields = { key: trader, authority };
    accounts.set(trader, traderAccountInfo(options.landedHeader?.(fields) ?? fields, RENT));
    slot += 10;
    signatures.set(signature, { slot, err: null, confirmationStatus: "finalized" });
    transactions.set(signature, {
      slot,
      blockTime: Math.floor(time / 1000),
      err: null,
      fee: EXPECTED_FEE_LAMPORTS,
      accountKeys: decodeWire(wire).accounts,
      preBalances: decodeWire(wire).accounts.map((a) => (a === feePayer ? before : 0n)),
      postBalances: decodeWire(wire).accounts.map((a) => (a === feePayer ? before - cost : 0n)),
      computeUnitsConsumed: 26_083,
    });
    events.push(`landed ${trader}`);
  };

  const rpc: SolanaRpc = {
    getGenesisHash: () => Promise.resolve("unused"),
    getAccount: (target) => {
      slot += 1;
      return Promise.resolve({ slot, account: accounts.get(target) ?? null });
    },
    getMultipleAccounts: (targets) => {
      slot += 1;
      return Promise.resolve({ slot, accounts: targets.map((t) => accounts.get(t) ?? null) });
    },
    getMinimumBalanceForRentExemption: () => Promise.resolve(RENT),
    getLatestBlockhash: () =>
      Promise.resolve({
        blockhash: "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY",
        lastValidBlockHeight: blockHeight + 150n,
      }),
    getBlockHeight: () => {
      blockHeight += 100n;
      return Promise.resolve(blockHeight);
    },
    simulateTransaction: (wire) => {
      events.push("simulate");
      const { feePayer, authority, trader } = partiesOf(wire);
      const before = accounts.get(feePayer)?.lamports ?? 0n;
      const after = before - RENT - EXPECTED_FEE_LAMPORTS;
      const keys = decodeWire(wire).accounts;
      const simulation: SimulationResult = {
        slot,
        err: null,
        logs: [
          `Program ${PHOENIX_PROGRAM_ID} invoke [1]`,
          `Program ${SYSTEM_PROGRAM_ID} invoke [2]`,
          `Program ${PHOENIX_PROGRAM_ID} invoke [1]`,
        ],
        accounts: [systemAccountInfo(after), traderAccountInfo({ key: trader, authority }, RENT)],
        unitsConsumed: 26_083,
        fee: EXPECTED_FEE_LAMPORTS,
        preBalances: keys.map((k) => (k === feePayer ? before : 0n)),
        postBalances: keys.map((k) => (k === feePayer ? after : k === trader ? RENT : 0n)),
        tokenBalanceEntries: 0,
        innerPrograms: [SYSTEM_PROGRAM_ID, PHOENIX_PROGRAM_ID],
        loadedAddressCount: 0,
      };
      return Promise.resolve(options.tamperSimulation?.(simulation) ?? simulation);
    },
    getSignatureStatus: (signature) => Promise.resolve(signatures.get(signature) ?? null),
    getTransaction: (signature) => Promise.resolve(transactions.get(signature) ?? null),
    getTokenAccountsByOwner: () => Promise.resolve([]),
  };

  const api: PhoenixApi = {
    buildRegisterIxs: (request) => {
      events.push(`build ${request.traderAuthority}`);
      const trader = request.traderAuthority === TRADE.authority ? TRADE.trader : HEDGE.trader;
      const response = clone(
        apiResponseFor({
          feePayer: request.txFeePayer,
          authority: request.traderAuthority,
          traderAccount: trader,
        }),
      );
      options.tamperBuild?.(response, request.traderAuthority);
      return Promise.resolve(response);
    },
    sendRegisterIxs: (request, alreadyLanded) => {
      events.push(`send ${request.traderAuthority}`);
      const index = sends;
      sends += 1;
      const signature = `stub-signature-${index}`;
      const behaviour = options.onSend?.(index) ?? "land";
      if (behaviour instanceof Error) {
        return Promise.reject(behaviour);
      }
      land(request.transaction, signature);
      if (behaviour === "land-then-throw-network") {
        return alreadyLanded().then((landed) =>
          landed ? "landed-without-response" : Promise.reject(new NetworkError("reset")),
        );
      }
      const response: SendRegisterResponse = {
        signature,
        traderPda: partiesOf(request.transaction).trader,
        traderOnboarder: PHOENIX_ONBOARDER,
        txFeePayer: request.txFeePayer,
        maxPositions: 128,
        includeRegisterTrader: true,
      };
      return Promise.resolve(response);
    },
  };

  const stubSigner: FeePayerSigner = {
    address: OWNER,
    sign: (transaction) => {
      const signature = `stub-signature-${signer.signs}`;
      signer.signs += 1;
      events.push("sign");
      // No cryptography: the unsigned wire transaction and a made-up signature string.
      return Promise.resolve({ wireBase64: wireBase64(transaction), signature });
    },
  };

  return {
    rpc,
    api,
    lines,
    receipts,
    events,
    signer,
    run: (send, feePayer = OWNER) =>
      runRegister(
        { derived, feePayer, send, apiBaseUrl: "https://perp-api.phoenix.trade" },
        {
          rpc,
          api,
          logger: createSilentLogger(),
          out: (line) => lines.push(line),
          loadSigner: () => {
            signer.loads += 1;
            events.push("load-key");
            return Promise.resolve(stubSigner);
          },
          saveReceipt: (receipt) => {
            if (options.failReceipt === true) {
              throw new Error("disk full");
            }
            receipts.push(receipt);
            return `/receipts/${receipt.role}.json`;
          },
          sleep: () => {
            time += 2000;
            return Promise.resolve();
          },
          now: () => new Date(time),
        },
      ),
  };
}

const text = (world: World): string => world.lines.join("\n");

describe("dry run", () => {
  it("validates and simulates both accounts, in order, and never loads the key", async () => {
    const world = createWorld();
    const outcome = await world.run(false);
    expect(outcome.exitCode).toBe(0);
    expect(outcome.roles).toEqual([
      { role: "trade", kind: "validated", simulated: true },
      { role: "hedge", kind: "validated", simulated: true },
    ]);
    expect(world.events).toEqual([
      `build ${TRADE.authority}`,
      "simulate",
      `build ${HEDGE.authority}`,
      "simulate",
    ]);
    expect(world.signer).toEqual({ loads: 0, signs: 0 });
    expect(world.receipts).toEqual([]);
    expect(text(world)).toContain("MODE: DRY RUN");
    expect(text(world)).toContain("DRY RUN: nothing was signed, nothing was sent.");
    expect(text(world)).toContain("0.027889040 SOL = rent 0.027879040 + fee 0.000010000");
    expect(text(world)).toContain("[0.027889040, 0.027899040] SOL");
    expect(text(world)).toContain(`creates ${TRADE.trader} for authority ${TRADE.authority}`);
  });

  it("reports an unfunded payer and skips the simulation instead of failing", async () => {
    const world = createWorld({ feePayerLamports: 0n });
    const outcome = await world.run(false);
    expect(outcome.exitCode).toBe(0);
    expect(outcome.roles).toEqual([
      { role: "trade", kind: "validated", simulated: false },
      { role: "hedge", kind: "validated", simulated: false },
    ]);
    expect(world.events).toEqual([`build ${TRADE.authority}`, `build ${HEDGE.authority}`]);
    expect(text(world)).toContain("payer unfunded: validation passed, simulation skipped");
  });

  it("reports an unfunded payer when the account does not exist at all", async () => {
    const world = createWorld();
    const stranger = syntheticAddress(0x66);
    const outcome = await world.run(false, stranger);
    expect(outcome.roles.map((r) => r.kind)).toEqual(["validated", "validated"]);
    expect(text(world)).toContain("payer unfunded: validation passed, simulation skipped");
  });

  it("stops at the allowlist when Phoenix adds an instruction", async () => {
    const world = createWorld({
      tamperBuild: (response) => {
        response.instructions.push(...clone(response.instructions.slice(1)));
      },
    });
    const outcome = await world.run(false);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "failed", stage: "validate" });
    expect(world.events.filter((e) => e === "simulate")).toEqual([]);
    expect(text(world)).toContain("INSTRUCTION_COUNT");
    expect(text(world)).toContain("Nothing was signed.");
  });

  it("stops at the cost assertion when the simulation debits too much", async () => {
    const world = createWorld({
      tamperSimulation: (simulation) => {
        const [feePayer, trader] = simulation.accounts;
        const extra = 1_000_000n;
        return {
          ...simulation,
          accounts: [
            feePayer == null ? null : { ...feePayer, lamports: feePayer.lamports - extra },
            trader ?? null,
          ],
          postBalances: simulation.postBalances?.map((b, i) => (i === 0 ? b - extra : b)),
        };
      },
    });
    const outcome = await world.run(false);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ kind: "failed", stage: "simulate" });
    expect(text(world)).toContain("outside the allowed range");
  });

  it("prints the logs of a failed simulation", async () => {
    const world = createWorld({
      tamperSimulation: (simulation) => ({
        ...simulation,
        err: { InstructionError: [1, { Custom: 4097 }] },
        logs: ["Program log: onboarder permission exhausted"],
      }),
    });
    const outcome = await world.run(false);
    expect(outcome.roles[0]).toMatchObject({ kind: "failed", stage: "simulate" });
    expect(text(world)).toContain("onboarder permission exhausted");
  });
});

describe("accounts that already exist", () => {
  const ready = traderAccountInfo({ key: TRADE.trader, authority: TRADE.authority });

  it("skips an account that is registered and activated, and goes on to the next", async () => {
    const world = createWorld({ accounts: new Map([[TRADE.trader, ready]]) });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(0);
    expect(outcome.roles[0]).toEqual({ role: "trade", kind: "already-registered" });
    expect(outcome.roles[1]).toMatchObject({ role: "hedge", kind: "registered" });
    expect(world.events).toEqual([
      `build ${HEDGE.authority}`,
      "simulate",
      "load-key",
      "sign",
      `send ${HEDGE.authority}`,
      `landed ${HEDGE.trader}`,
    ]);
    expect(text(world)).toContain("SKIPPED: already registered and activated, nothing to pay");
  });

  it("does nothing at all when both exist", async () => {
    const world = createWorld({
      accounts: new Map([
        [TRADE.trader, ready],
        [HEDGE.trader, traderAccountInfo({ key: HEDGE.trader, authority: HEDGE.authority })],
      ]),
    });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(0);
    expect(outcome.roles.map((r) => r.kind)).toEqual(["already-registered", "already-registered"]);
    expect(world.events).toEqual([]);
    expect(world.signer.loads).toBe(0);
  });

  it("stops, without signing anything, on an account a stranger registered without activation", async () => {
    const preRegistered = traderAccountInfo({
      key: TRADE.trader,
      authority: TRADE.authority,
      capabilityFlags: 0x6,
      preferenceBits: 0,
    });
    const world = createWorld({ accounts: new Map([[TRADE.trader, preRegistered]]) });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "needs-attention" });
    expect(outcome.roles[1]).toMatchObject({ role: "hedge", kind: "not-attempted" });
    expect(world.events).toEqual([]);
    expect(world.signer.loads).toBe(0);
    expect(text(world)).toContain("NEEDS ATTENTION");
  });

  it("in a dry run, reports that account and still checks the other", async () => {
    const world = createWorld({
      accounts: new Map([[TRADE.trader, systemAccountInfo(1_000_000n)]]),
    });
    const outcome = await world.run(false);
    expect(outcome.exitCode).toBe(2);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "needs-attention" });
    expect(outcome.roles[1]).toEqual({ role: "hedge", kind: "validated", simulated: true });
    expect(text(world)).toContain("not owned by Phoenix");
  });
});

describe("--send", () => {
  it("registers trade then hedge, strictly in sequence, and writes two receipts", async () => {
    const world = createWorld();
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(0);
    expect(world.events).toEqual([
      `build ${TRADE.authority}`,
      "simulate",
      "load-key",
      "sign",
      `send ${TRADE.authority}`,
      `landed ${TRADE.trader}`,
      `build ${HEDGE.authority}`,
      "simulate",
      "sign",
      `send ${HEDGE.authority}`,
      `landed ${HEDGE.trader}`,
    ]);
    expect(world.signer).toEqual({ loads: 1, signs: 2 });
    expect(outcome.roles).toEqual([
      {
        role: "trade",
        kind: "registered",
        signature: "stub-signature-0",
        slot: expect.any(Number) as number,
        receiptPath: "/receipts/trade.json",
      },
      {
        role: "hedge",
        kind: "registered",
        signature: "stub-signature-1",
        slot: expect.any(Number) as number,
        receiptPath: "/receipts/hedge.json",
      },
    ]);
    expect(world.receipts.map((r) => r.role)).toEqual(["trade", "hedge"]);
    const [trade] = world.receipts;
    expect(trade?.addresses).toMatchObject({
      programId: PROGRAM_ID,
      owner: OWNER,
      authority: TRADE.authority,
      traderAccount: TRADE.trader,
      feePayer: OWNER,
    });
    expect(trade?.transaction).toMatchObject({
      signature: "stub-signature-0",
      confirmationStatus: "finalized",
      feeLamports: "10000",
      feePayerDebitLamports: "27889040",
    });
    expect(trade?.traderAccountAfter.header).toMatchObject({
      authority: TRADE.authority,
      capabilityFlagsHex: "0x3e",
      preferenceBits: 2,
      maxPositions: 128,
      delegated: false,
    });
    expect(trade?.traderAccountAfter.problems).toEqual([]);
    expect(text(world)).toContain("MODE: SEND (real funds)");
    expect(text(world)).toContain("REGISTERED AND ACTIVATED");
  });

  it("sends exactly the allowlisted transaction", async () => {
    const sent: string[] = [];
    const world = createWorld();
    const original = world.api.sendRegisterIxs.bind(world.api);
    world.api.sendRegisterIxs = (request, alreadyLanded) => {
      sent.push(request.transaction);
      return original(request, alreadyLanded);
    };
    await world.run(true);
    expect(sent).toHaveLength(2);
    const first = decodeWire(sent[0] ?? "");
    expect(first.instructions).toHaveLength(2);
    expect(first.instructions[0]?.dataHex).toBe(REGISTER_TRADER_DATA_HEX);
    expect(first.instructions[0]?.accounts.slice(3, 6)).toEqual([
      OWNER,
      TRADE.authority,
      TRADE.trader,
    ]);
    expect(first.instructions[1]?.accounts).not.toContain(OWNER);
  });

  it("refuses to start when the fee payer cannot pay for both", async () => {
    const world = createWorld({ feePayerLamports: 30_000_000n });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles.map((r) => r.kind)).toEqual(["not-attempted", "not-attempted"]);
    expect(world.events).toEqual([]);
    expect(world.signer.loads).toBe(0);
    expect(text(world)).toContain("Nothing was signed.");
  });

  it("signs nothing when the allowlist refuses the first response", async () => {
    const world = createWorld({
      tamperBuild: (response) => {
        response.instructions[1]?.keys.push({
          pubkey: response.txFeePayer,
          isSigner: true,
          isWritable: true,
        });
      },
    });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "failed", stage: "validate" });
    expect(outcome.roles[1]).toMatchObject({ role: "hedge", kind: "not-attempted" });
    expect(world.events).toEqual([`build ${TRADE.authority}`]);
    expect(world.signer).toEqual({ loads: 0, signs: 0 });
    expect(text(world)).toContain("FEE_PAYER_ROLE");
  });

  it("does not attempt the second registration when Phoenix refuses the first", async () => {
    const world = createWorld({
      onSend: () =>
        new HttpError("send-register-ixs: HTTP 403", {
          status: 403,
          bodySnippet: '{"error":"off-curve authority not allowed"}',
        }),
    });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "failed", stage: "send" });
    expect(outcome.roles[1]).toMatchObject({ role: "hedge", kind: "not-attempted" });
    expect(world.events.filter((e) => e.startsWith("send"))).toEqual([`send ${TRADE.authority}`]);
    expect(world.receipts).toEqual([]);
    expect(text(world)).toContain("off-curve authority not allowed");
    expect(text(world)).toContain("whether Phoenix accepts an off-curve PDA authority");
  });

  it("reports a refused second authority as the answer to the gate, keeping the first receipt", async () => {
    const world = createWorld({
      onSend: (index) =>
        index === 0
          ? "land"
          : new HttpError("send-register-ixs: HTTP 400", {
              status: 400,
              bodySnippet: '{"error":"fee payer already onboarded a trader"}',
            }),
    });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "registered" });
    expect(outcome.roles[1]).toMatchObject({ role: "hedge", kind: "failed", stage: "send" });
    expect(world.receipts.map((r) => r.role)).toEqual(["trade"]);
    expect(text(world)).toContain("a second authority paid by the same fee payer");
    expect(text(world)).toContain("fee payer already onboarded a trader");
  });

  it("reports a rate limit as a rate limit, after the blockhash expired unused", async () => {
    const world = createWorld({
      onSend: () => new HttpError("send-register-ixs: HTTP 429", { status: 429, bodySnippet: "" }),
    });
    const outcome = await world.run(true);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "failed", stage: "send" });
    expect(outcome.roles[1]).toMatchObject({ kind: "not-attempted" });
    expect(text(world)).toContain("HTTP 429 is a rate limit, not a refusal of the authority");
  });

  it("recognises a transaction that landed although the request failed", async () => {
    const world = createWorld({
      onSend: (index) => (index === 0 ? "land-then-throw-network" : "land"),
    });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(0);
    expect(outcome.roles.map((r) => r.kind)).toEqual(["registered", "registered"]);
    expect(world.receipts[0]?.phoenixApi.sendRegisterIxsResponse).toBeNull();
    expect(world.receipts[1]?.phoenixApi.sendRegisterIxsResponse).not.toBeNull();
  });

  it("stops after the first when the account on chain is not what was registered", async () => {
    const world = createWorld({
      landedHeader: (fields) => ({ ...fields, capabilityFlags: 0x6 }),
    });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "failed", stage: "verify" });
    expect(outcome.roles[1]).toMatchObject({ role: "hedge", kind: "not-attempted" });
    // The transaction happened, so its receipt exists, with the problem in it.
    expect(world.receipts).toHaveLength(1);
    expect(world.receipts[0]?.traderAccountAfter.problems[0]).toContain("not activated");
  });

  it("prints the receipt when it cannot be written, and says so in the exit code", async () => {
    const world = createWorld({ failReceipt: true });
    const outcome = await world.run(true);
    expect(outcome.exitCode).toBe(1);
    expect(outcome.roles.map((r) => r.kind)).toEqual(["registered", "registered"]);
    expect(text(world)).toContain("NOT WRITTEN");
    expect(text(world)).toContain('"schema": "vigil.g0-mainnet.register-receipt/1"');
  });

  it("refuses a key that is not the fee payer's", async () => {
    const world = createWorld({
      accounts: new Map([[syntheticAddress(0x66), systemAccountInfo(100_000_000n)]]),
    });
    const outcome = await world.run(true, syntheticAddress(0x66));
    expect(outcome.roles[0]).toMatchObject({ role: "trade", kind: "failed", stage: "sign" });
    expect(world.signer.signs).toBe(0);
    expect(world.events.filter((e) => e.startsWith("send"))).toEqual([]);
  });
});

describe("limits", () => {
  it("never accepts a rent above the hard ceiling", async () => {
    const world = createWorld();
    world.rpc.getMinimumBalanceForRentExemption = () =>
      Promise.resolve(ABSOLUTE_MAX_DEBIT_LAMPORTS);
    await expect(world.run(false)).rejects.toThrow(/hard ceiling/);
  });
});
