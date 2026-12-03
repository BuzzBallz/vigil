/**
 * The `unwind` and `lut` commands end to end over a fake chain and a fake
 * quote service: the canned mainnet answer "program not deployed" stops both
 * before anything else; a synthetic deployed state (encoded here, decoded by
 * the decoders pinned to the fixture) runs the dry run, and the `--send` path
 * signs with a throwaway key made in memory. No network, no real key.
 */

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  getAddressDecoder,
  getAddressEncoder,
  getCompiledTransactionMessageDecoder,
  getTransactionDecoder,
} from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";
import { afterAll, describe, expect, it } from "vitest";

import { base64ToBytes, hexToBytes } from "../src/bytes.ts";
import {
  ACTIVE_TRADER_BUFFER,
  GLOBAL_TRADER_INDEX,
  MAINNET_GENESIS_HASH,
  MAINNET_USDC_MINT,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
} from "../src/constants.ts";
import { KeypairError } from "../src/errors.ts";
import { readKeyPairSigner } from "../src/keypair.ts";
import { createSilentLogger } from "../src/logger.ts";
import type { AccountInfo, SimulationResult, SolanaRpc } from "../src/rpc.ts";
import { createSolanaRpc } from "../src/rpc.ts";
import { assertProgramDeployed, createChainWriter } from "../src/unwind/chain.ts";
import type { ChainWriter } from "../src/unwind/chain.ts";
import { LookupTableError, ProgramNotDeployedError } from "../src/unwind/errors.ts";
import {
  ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
  BPF_LOADER_UPGRADEABLE_ID,
  TSLAX_MINT,
} from "../src/unwind/ids.ts";
import {
  deriveAssetAddress,
  deriveAssociatedTokenAddress,
  deriveOwnerKeys,
  mainnetNetwork,
} from "../src/unwind/keys.ts";
import type { OwnerKeys } from "../src/unwind/keys.ts";
import { runLut } from "../src/unwind/lut-flow.ts";
import type { LutDeps } from "../src/unwind/lut-flow.ts";
import { vigilLookupTableEntries } from "../src/unwind/lut.ts";
import type { QuoteClient } from "../src/unwind/quote-client.ts";
import type { SwapInstructions } from "../src/unwind/route.ts";
import { signAsOwner } from "../src/unwind/send.ts";
import { runUnwind } from "../src/unwind/unwind-flow.ts";
import type { UnwindDeps, UnwindOptions, UnwindReceipt } from "../src/unwind/unwind-flow.ts";
import { syntheticAddress } from "./helpers.ts";
import {
  cannedLookupTable,
  cannedRoute,
  PLACEHOLDER_OWNER,
  readCanned,
  VIGIL_PROGRAM_ID,
} from "./unwind-setup.ts";

const logger = createSilentLogger();
const noSleep = (): Promise<void> => Promise.resolve();
const encoder = getAddressEncoder();
const directory = mkdtempSync(join(tmpdir(), "unwind-flow-test-"));
afterAll(() => {
  rmSync(directory, { recursive: true, force: true });
});

// ---------------------------------------------------------------- encoders

function put(data: Uint8Array, offset: number, value: Address): void {
  data.set(encoder.encode(value), offset);
}

function poolData(keys: OwnerKeys): Uint8Array {
  const network = mainnetNetwork(VIGIL_PROGRAM_ID, MAINNET_USDC_MINT);
  const data = new Uint8Array(472);
  data.set(hexToBytes("f19a6d0411b16dbc"), 0);
  put(data, 8, syntheticAddress(0x0a));
  put(data, 40, MAINNET_USDC_MINT);
  put(data, 72, network.phusdMint);
  put(data, 104, keys.usdcVault);
  put(data, 136, keys.phusdTransit);
  put(data, 168, network.phusdGlobalVault);
  put(data, 200, network.perpAssetMap);
  put(data, 232, network.withdrawQueue);
  return data;
}

function marginData(
  keys: OwnerKeys,
  positions: readonly { mint: Address; amount: bigint }[],
): Uint8Array {
  const data = new Uint8Array(543);
  const view = new DataView(data.buffer);
  data.set(hexToBytes("85dcadd5b3d32bee"), 0);
  put(data, 8, keys.pool);
  put(data, 40, keys.owner);
  put(data, 72, keys.tradePhusd);
  put(data, 104, keys.tradeTrader);
  put(data, 136, keys.hedgeTrader);
  data[184] = 1;
  data[189] = 5;
  positions.forEach((position, slot) => {
    put(data, 190 + 40 * slot, position.mint);
    view.setBigUint64(222 + 40 * slot, position.amount, true);
  });
  view.setBigUint64(510, 9_900_000n, true);
  return data;
}

function assetData(pool: Address): Uint8Array {
  const data = new Uint8Array(534);
  data.set(hexToBytes("eab4f1fc8be0a008"), 0);
  put(data, 8, pool);
  put(data, 40, TSLAX_MINT);
  put(data, 72, SPL_TOKEN_2022_PROGRAM_ID);
  data[104] = 8;
  data[108] = 0; // PhoenixIndex { u32 }
  put(data, 117, syntheticAddress(0x41));
  put(data, 149, syntheticAddress(0x42));
  return data;
}

function tokenData(mint: Address, owner: Address, amount: bigint): Uint8Array {
  const data = new Uint8Array(165);
  put(data, 0, mint);
  put(data, 32, owner);
  new DataView(data.buffer).setBigUint64(64, amount, true);
  return data;
}

function lutData(authority: Address, addresses: readonly Address[]): Uint8Array {
  const data = new Uint8Array(56 + 32 * addresses.length);
  const view = new DataView(data.buffer);
  view.setUint32(0, 1, true);
  view.setBigUint64(4, 0xffff_ffff_ffff_ffffn, true);
  data[21] = 1;
  put(data, 22, authority);
  addresses.forEach((address, i) => {
    put(data, 56 + 32 * i, address);
  });
  return data;
}

function headerData(): Uint8Array {
  const data = new Uint8Array(64);
  data[52] = 1;
  return data;
}

function healthData(debt: bigint, mint: Address, amount: bigint, value: bigint): Uint8Array {
  const data = new Uint8Array(64 + 120);
  const view = new DataView(data.buffer);
  data[0] = 1;
  data[1] = 1;
  data[7] = 0b111;
  view.setBigUint64(24, 30_000_000n, true); // C_init
  view.setBigUint64(32, 32_000_000n, true); // C_maint
  view.setBigUint64(48, debt, true);
  view.setBigInt64(56, 30_000_000n - debt, true);
  put(data, 64, mint);
  view.setBigUint64(96, amount, true);
  view.setBigUint64(128, value, true); // value_init
  view.setBigUint64(136, value, true); // value
  return data;
}

// ---------------------------------------------------------------- fakes

const account = (owner: Address, data: Uint8Array, executable = false): AccountInfo => ({
  lamports: 1_000_000n,
  owner,
  data,
  executable,
});

function simulation(fields: Partial<SimulationResult>): SimulationResult {
  return {
    slot: 1,
    err: null,
    logs: [],
    accounts: [],
    unitsConsumed: 210_000,
    fee: undefined,
    preBalances: undefined,
    postBalances: undefined,
    tokenBalanceEntries: undefined,
    innerPrograms: undefined,
    loadedAddressCount: undefined,
    ...fields,
  };
}

interface World {
  readonly rpc: SolanaRpc;
  readonly accounts: Map<Address, AccountInfo>;
  readonly simulated: string[];
}

function fakeRpc(
  accounts: Map<Address, AccountInfo>,
  simulate: (wire: string, addresses: readonly Address[], index: number) => SimulationResult,
): World {
  const simulated: string[] = [];
  const rpc: SolanaRpc = {
    getGenesisHash: () => Promise.resolve(MAINNET_GENESIS_HASH),
    getAccount: (address) => Promise.resolve({ slot: 10, account: accounts.get(address) ?? null }),
    getMultipleAccounts: (addresses) =>
      Promise.resolve({ slot: 10, accounts: addresses.map((a) => accounts.get(a) ?? null) }),
    getMinimumBalanceForRentExemption: (space) => Promise.resolve(BigInt((space + 128) * 5080)),
    getLatestBlockhash: () =>
      Promise.resolve({
        blockhash: "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY",
        lastValidBlockHeight: 1_000n,
      }),
    getBlockHeight: () => Promise.resolve(900n),
    simulateTransaction: (wire, addresses) => {
      simulated.push(wire);
      return Promise.resolve(simulate(wire, addresses, simulated.length - 1));
    },
    getSignatureStatus: () =>
      Promise.resolve({ slot: 11, err: null, confirmationStatus: "confirmed" as const }),
    getTransaction: () =>
      Promise.resolve({
        slot: 11,
        blockTime: 1_764_800_000,
        err: null,
        fee: 5000n,
        accountKeys: [],
        preBalances: [],
        postBalances: [],
        computeUnitsConsumed: 210_000,
      }),
    getTokenAccountsByOwner: () => Promise.resolve([]),
  };
  return { rpc, accounts, simulated };
}

function quotesFor(swap: SwapInstructions): QuoteClient & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    quote: () => {
      calls.push("quote");
      return Promise.resolve(cannedRoute("0.06").quote);
    },
    swapInstructions: () => {
      calls.push("swap-instructions");
      return Promise.resolve(swap);
    },
  };
}

const failingWriter: ChainWriter = {
  getSlot: () => Promise.resolve(476_830_000n),
  sendTransaction: () => Promise.reject(new Error("the dry run must not send")),
};

/** A deployed Vigil, a margin account holding 0.06 TSLAx with a 10 USDC debt, and the tables. */
async function deployedWorld(owner: Address): Promise<{
  world: World;
  keys: OwnerKeys;
  vigilTable: Address;
  ownerAccount: Address;
  ownerUsdc: Address;
}> {
  const network = mainnetNetwork(VIGIL_PROGRAM_ID, MAINNET_USDC_MINT);
  const keys = await deriveOwnerKeys(network, owner);
  const asset = await deriveAssetAddress(VIGIL_PROGRAM_ID, keys.pool, TSLAX_MINT);
  const ownerAccount = await deriveAssociatedTokenAddress(
    owner,
    TSLAX_MINT,
    SPL_TOKEN_2022_PROGRAM_ID,
  );
  const ownerUsdc = await deriveAssociatedTokenAddress(
    owner,
    MAINNET_USDC_MINT,
    SPL_TOKEN_PROGRAM_ID,
  );
  const vigilTable = syntheticAddress(0x77);
  const entries = vigilLookupTableEntries({
    network,
    keys,
    positions: [
      {
        label: "TSLAx",
        asset,
        mint: TSLAX_MINT,
        tokenProgram: SPL_TOKEN_2022_PROGRAM_ID,
        escrow: await import("../src/unwind/keys.ts").then((m) =>
          m.deriveEscrowAddress(VIGIL_PROGRAM_ID, keys.marginAccount, TSLAX_MINT),
        ),
        ownerAccount,
        orderbook: syntheticAddress(0x41),
        splineCollection: syntheticAddress(0x42),
      },
    ],
    ownerUsdc,
  });
  const route = cannedLookupTable("E28C");
  const accounts = new Map<Address, AccountInfo>([
    [VIGIL_PROGRAM_ID, account(BPF_LOADER_UPGRADEABLE_ID, new Uint8Array(36), true)],
    [keys.pool, account(VIGIL_PROGRAM_ID, poolData(keys))],
    [
      keys.marginAccount,
      account(VIGIL_PROGRAM_ID, marginData(keys, [{ mint: TSLAX_MINT, amount: 6_000_000n }])),
    ],
    [asset, account(VIGIL_PROGRAM_ID, assetData(keys.pool))],
    [GLOBAL_TRADER_INDEX, account(PHOENIX_PROGRAM_ID, headerData())],
    [ACTIVE_TRADER_BUFFER, account(PHOENIX_PROGRAM_ID, headerData())],
    [ownerAccount, account(SPL_TOKEN_2022_PROGRAM_ID, tokenData(TSLAX_MINT, owner, 0n))],
    [
      vigilTable,
      account(
        ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
        lutData(
          owner,
          entries.map((e) => e.address),
        ),
      ),
    ],
    [route.address, account(ADDRESS_LOOKUP_TABLE_PROGRAM_ID, route.data)],
  ]);
  const marginAfter = account(VIGIL_PROGRAM_ID, marginData(keys, []));
  const world = fakeRpc(accounts, (wire, addresses, index) => {
    if (index === 0) {
      return simulation({
        returnData: {
          programId: VIGIL_PROGRAM_ID,
          data: healthData(10_000_000n, TSLAX_MINT, 6_000_000n, 25_600_000n),
        },
      });
    }
    return simulation({
      accounts: addresses.map((a) =>
        a === keys.marginAccount
          ? marginAfter
          : a === ownerAccount
            ? account(SPL_TOKEN_2022_PROGRAM_ID, tokenData(TSLAX_MINT, owner, 0n))
            : account(SPL_TOKEN_PROGRAM_ID, tokenData(MAINNET_USDC_MINT, owner, 15_449_294n)),
      ),
    });
  });
  return { world, keys, vigilTable, ownerAccount, ownerUsdc };
}

function options(owner: Address, vigilTable: Address, send = false): UnwindOptions {
  return {
    programId: VIGIL_PROGRAM_ID,
    usdcMint: MAINNET_USDC_MINT,
    owner,
    mint: TSLAX_MINT,
    amount: "all",
    slippageBps: 50,
    caps: { maxSlippageBps: 100, maxPriceImpactBps: 50 },
    maxDiscountBps: 300,
    maxAccountsHint: 24,
    lookupTable: vigilTable,
    computeUnitPriceMicroLamports: 0n,
    send,
  };
}

function deps(
  world: World,
  quotes: QuoteClient,
  lines: string[],
  extra: Partial<UnwindDeps> = {},
): UnwindDeps {
  return {
    rpc: world.rpc,
    writer: failingWriter,
    quotes,
    logger,
    out: (line) => lines.push(line),
    loadSigner: () => Promise.reject(new Error("the dry run must not read a key")),
    saveReceipt: () => {
      throw new Error("the dry run must not write a receipt");
    },
    sleep: noSleep,
    now: () => new Date("2026-12-03T12:00:00Z"),
    ...extra,
  };
}

// ---------------------------------------------------------------- tests

describe("the program is not deployed (mainnet's answer of 3 Dec 2026)", () => {
  const canned = readCanned("rpc-program-not-deployed.json") as { result: unknown };

  function rpcAnswering(): SolanaRpc {
    return createSolanaRpc({
      url: "https://rpc.invalid",
      logger,
      sleep: noSleep,
      fetch: (_url, init) => {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as {
          id: number;
          method: string;
        };
        const result = body.method === "getGenesisHash" ? MAINNET_GENESIS_HASH : canned.result;
        return Promise.resolve(Response.json({ jsonrpc: "2.0", id: body.id, result }));
      },
    });
  }

  it("assertProgramDeployed says so", async () => {
    await expect(assertProgramDeployed(rpcAnswering(), VIGIL_PROGRAM_ID)).rejects.toThrow(
      /not deployed/,
    );
  });

  it("control: an executable program of the upgradeable loader passes; a plain account does not", async () => {
    const deployed = fakeRpc(
      new Map([[VIGIL_PROGRAM_ID, account(BPF_LOADER_UPGRADEABLE_ID, new Uint8Array(36), true)]]),
      () => simulation({}),
    );
    await expect(assertProgramDeployed(deployed.rpc, VIGIL_PROGRAM_ID)).resolves.toBeUndefined();
    const plain = fakeRpc(
      new Map([[VIGIL_PROGRAM_ID, account(syntheticAddress(1), new Uint8Array(0))]]),
      () => simulation({}),
    );
    await expect(assertProgramDeployed(plain.rpc, VIGIL_PROGRAM_ID)).rejects.toBeInstanceOf(
      ProgramNotDeployedError,
    );
  });

  it("unwind stops before asking for a quote, reading a key or simulating", async () => {
    const quotes = quotesFor(cannedRoute("0.06").swap);
    const world = { rpc: rpcAnswering(), accounts: new Map(), simulated: [] };
    await expect(
      runUnwind(options(PLACEHOLDER_OWNER, syntheticAddress(0x77)), deps(world, quotes, [])),
    ).rejects.toBeInstanceOf(ProgramNotDeployedError);
    expect(quotes.calls).toEqual([]);
  });

  it("lut stops the same way", async () => {
    const lines: string[] = [];
    const lutDeps: LutDeps = {
      rpc: rpcAnswering(),
      writer: failingWriter,
      logger,
      out: (line) => lines.push(line),
      loadSigner: () => Promise.reject(new Error("no key")),
      saveReceipt: () => "",
      sleep: noSleep,
      now: () => new Date(),
    };
    await expect(
      runLut(
        {
          programId: VIGIL_PROGRAM_ID,
          usdcMint: MAINNET_USDC_MINT,
          owner: PLACEHOLDER_OWNER,
          existing: null,
          send: false,
        },
        lutDeps,
      ),
    ).rejects.toBeInstanceOf(ProgramNotDeployedError);
    expect(lines).toEqual([]);
  });

  it("the chain writer's getSlot parses a slot; a non-number is a shape error", async () => {
    const writer = createChainWriter({
      url: "https://rpc.invalid",
      logger,
      sleep: noSleep,
      fetch: () => Promise.resolve(Response.json({ jsonrpc: "2.0", id: 1, result: 476_830_247 })),
    });
    await expect(writer.getSlot("finalized")).resolves.toBe(476_830_247n);
    const broken = createChainWriter({
      url: "https://rpc.invalid",
      logger,
      sleep: noSleep,
      fetch: () => Promise.resolve(Response.json({ jsonrpc: "2.0", id: 1, result: "x" })),
    });
    await expect(broken.getSlot("finalized")).rejects.toThrow(/slot/);
  });
});

describe("a dry run against a deployed state (synthetic)", () => {
  it("reads, quotes, composes, simulates twice and prints the plan; nothing is signed", async () => {
    const { world, vigilTable } = await deployedWorld(PLACEHOLDER_OWNER);
    const quotes = quotesFor(cannedRoute("0.06").swap);
    const lines: string[] = [];
    const code = await runUnwind(
      options(PLACEHOLDER_OWNER, vigilTable),
      deps(world, quotes, lines),
    );
    expect(code).toBe(0);
    expect(quotes.calls).toEqual(["quote", "swap-instructions"]);
    expect(world.simulated).toHaveLength(3); // view_health, then the unwind twice
    const text = lines.join("\n");
    expect(text).toContain("debt now (D, rounded up)          : 10.000000 USDC");
    expect(text).toContain(
      "comes back at least               : 25.449294 USDC (or the transaction fails)",
    );
    expect(text).toContain("repaid at least                   : 10.000000 USDC");
    expect(text).toContain("stays with the owner              : at least 15.449294 USDC");
    expect(text).toContain("accounts locked                   : 48 of 64 (16 left)");
    expect(text).toContain("DRY RUN");
    // The second pass carries the measured limit: 210,000 × 1.25 + 10,000.
    const last = getTransactionDecoder().decode(base64ToBytes(world.simulated[2] ?? ""));
    const message = getCompiledTransactionMessageDecoder().decode(last.messageBytes);
    if (message.version !== 0) {
      throw new Error("expected a version 0 message");
    }
    expect(
      new DataView(Uint8Array.from(message.instructions[0]?.data ?? []).buffer).getUint32(1, true),
    ).toBe(272_500);
  });

  it("refuses without Vigil's table, naming the command that creates it", async () => {
    const { world } = await deployedWorld(PLACEHOLDER_OWNER);
    const quotes = quotesFor(cannedRoute("0.06").swap);
    const run = runUnwind(
      options(PLACEHOLDER_OWNER, syntheticAddress(0x78)),
      deps(world, quotes, []),
    );
    await expect(run).rejects.toBeInstanceOf(LookupTableError);
    await expect(run).rejects.toThrow(/pnpm run lut/);
    expect(quotes.calls).toEqual([]);
    expect(world.simulated).toEqual([]);
  });

  it("the lut dry run lists 37 addresses with their reasons and simulates the first transaction", async () => {
    const { world } = await deployedWorld(PLACEHOLDER_OWNER);
    const lines: string[] = [];
    const code = await runLut(
      {
        programId: VIGIL_PROGRAM_ID,
        usdcMint: MAINNET_USDC_MINT,
        owner: PLACEHOLDER_OWNER,
        existing: null,
        send: false,
      },
      {
        rpc: world.rpc,
        writer: failingWriter,
        logger,
        out: (line) => lines.push(line),
        loadSigner: () => Promise.reject(new Error("no key in a dry run")),
        saveReceipt: () => "",
        sleep: noSleep,
        now: () => new Date(),
      },
    );
    expect(code).toBe(0);
    const text = lines.join("\n");
    expect(text).toContain("Addresses it must hold (37), and why");
    expect(text).toContain("0.006949440 SOL for 1240 bytes (37 addresses)");
    expect(text).toContain("DRY RUN");
    expect(world.simulated).toHaveLength(1);
  });

  it("extending a complete table does nothing", async () => {
    const { world, vigilTable } = await deployedWorld(PLACEHOLDER_OWNER);
    const lines: string[] = [];
    const code = await runLut(
      {
        programId: VIGIL_PROGRAM_ID,
        usdcMint: MAINNET_USDC_MINT,
        owner: PLACEHOLDER_OWNER,
        existing: vigilTable,
        send: false,
      },
      {
        rpc: world.rpc,
        writer: failingWriter,
        logger,
        out: (line) => lines.push(line),
        loadSigner: () => Promise.reject(new Error("no key")),
        saveReceipt: () => "",
        sleep: noSleep,
        now: () => new Date(),
      },
    );
    expect(code).toBe(0);
    expect(lines.at(-1)).toBe("The table already holds every address: nothing to do.");
    expect(world.simulated).toHaveLength(0);
  });
});

// ---------------------------------------------------------------- the --send path, throwaway key

interface ThrowawayKey {
  readonly address: Address;
  readonly publicKey: CryptoKey;
  readonly path: string;
}

async function throwawayKey(name: string): Promise<ThrowawayKey> {
  const pair = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  if (!("publicKey" in pair)) {
    throw new Error("test setup: expected an ed25519 key pair");
  }
  const publicRaw = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
  const pkcs8 = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
  const path = join(directory, name);
  writeFileSync(path, JSON.stringify([...pkcs8.slice(-32), ...publicRaw]), { mode: 0o600 });
  return { address: getAddressDecoder().decode(publicRaw), publicKey: pair.publicKey, path };
}

/** The canned route, its placeholder owner and owner accounts replaced by another owner's. */
async function retarget(owner: Address): Promise<SwapInstructions> {
  const { swap } = cannedRoute("0.06");
  const map = new Map<Address, Address>([
    [PLACEHOLDER_OWNER, owner],
    [
      await deriveAssociatedTokenAddress(PLACEHOLDER_OWNER, TSLAX_MINT, SPL_TOKEN_2022_PROGRAM_ID),
      await deriveAssociatedTokenAddress(owner, TSLAX_MINT, SPL_TOKEN_2022_PROGRAM_ID),
    ],
    [
      await deriveAssociatedTokenAddress(
        PLACEHOLDER_OWNER,
        MAINNET_USDC_MINT,
        SPL_TOKEN_PROGRAM_ID,
      ),
      await deriveAssociatedTokenAddress(owner, MAINNET_USDC_MINT, SPL_TOKEN_PROGRAM_ID),
    ],
  ]);
  const swapOf = (ix: Instruction): Instruction => ({
    ...ix,
    accounts: (ix.accounts ?? []).map((meta) => ({
      ...meta,
      address: map.get(meta.address) ?? meta.address,
    })),
  });
  return { ...swap, setup: swap.setup.map(swapOf), swap: swapOf(swap.swap) };
}

describe("--send with a throwaway key", () => {
  it("signs as the owner, sends once, confirms, reads back and writes the receipt", async () => {
    const key = await throwawayKey("owner.json");
    const { world, keys, vigilTable } = await deployedWorld(key.address);
    const sent: string[] = [];
    const receipts: UnwindReceipt[] = [];
    const lines: string[] = [];
    const writer: ChainWriter = {
      getSlot: () => Promise.resolve(1n),
      sendTransaction: async (wire) => {
        sent.push(wire);
        // The node would put the transaction on chain: the margin account is now empty.
        world.accounts.set(keys.marginAccount, account(VIGIL_PROGRAM_ID, marginData(keys, [])));
        const bytes = base64ToBytes(wire);
        const { getBase58Decoder } = await import("@solana/kit");
        return getBase58Decoder().decode(bytes.subarray(1, 65));
      },
    };
    const code = await runUnwind(
      options(key.address, vigilTable, true),
      deps(world, quotesFor(await retarget(key.address)), lines, {
        writer,
        loadSigner: () => readKeyPairSigner(key.path, "--keypair", logger),
        saveReceipt: (receipt) => {
          receipts.push(receipt);
          return join(directory, "receipt.json");
        },
      }),
    );
    expect(lines.join("\n")).not.toContain("NOT CONFIRMED");
    expect(code).toBe(0);
    expect(sent).toHaveLength(1);
    // One signature, valid for the message, checked with WebCrypto on the wire bytes.
    const wire = base64ToBytes(sent[0] ?? "");
    expect(wire[0]).toBe(1);
    expect(
      await crypto.subtle.verify("Ed25519", key.publicKey, wire.slice(1, 65), wire.slice(65)),
    ).toBe(true);
    expect(receipts[0]).toMatchObject({
      schema: "vigil.unwind-receipt/1",
      owner: key.address,
      amount: "6000000",
      debtBefore: "10000000",
      guaranteedMinimum: "25449294",
      fullExit: true,
      after: { positions: [] },
    });
    expect(JSON.stringify(receipts[0])).not.toContain(directory);
  });

  it("refuses a key that is not the owner's, before anything is sent", async () => {
    const key = await throwawayKey("owner2.json");
    const other = await throwawayKey("someone-else.json");
    const { world, vigilTable } = await deployedWorld(key.address);
    const sent: string[] = [];
    await expect(
      runUnwind(
        options(key.address, vigilTable, true),
        deps(world, quotesFor(await retarget(key.address)), [], {
          writer: {
            getSlot: () => Promise.resolve(1n),
            sendTransaction: (wire) => {
              sent.push(wire);
              return Promise.resolve("x");
            },
          },
          loadSigner: () => readKeyPairSigner(other.path, "--keypair", logger),
        }),
      ),
    ).rejects.toBeInstanceOf(KeypairError);
    expect(sent).toEqual([]);
  });

  it("signAsOwner refuses a transaction that needs another signer", async () => {
    const key = await throwawayKey("owner3.json");
    const signer = await readKeyPairSigner(key.path, "--keypair", logger);
    const { compileFor } = await import("../src/unwind/lut-flow.ts");
    const transaction = compileFor(
      PLACEHOLDER_OWNER,
      { blockhash: "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY", lastValidBlockHeight: 1n },
      [],
    );
    await expect(signAsOwner(signer, transaction)).rejects.toThrow(/only/);
  });
});
