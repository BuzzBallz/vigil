/**
 * A fake chain for the command flows: encoders of Vigil's and Phoenix's
 * accounts (decoded by the decoders pinned to the fixture), a fake RPC with
 * scripted simulations, and throwaway keys made in memory. Test-only.
 */

import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { getAddressDecoder, getAddressEncoder } from "@solana/kit";
import type { Address } from "@solana/kit";

import { hexToBytes } from "../src/bytes.ts";
import {
  ACTIVE_TRADER_BUFFER,
  GLOBAL_TRADER_INDEX,
  MAINNET_GENESIS_HASH,
  MAINNET_USDC_MINT,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
} from "../src/constants.ts";
import type { AccountInfo, SimulationResult, SolanaRpc } from "../src/rpc.ts";
import type { ChainWriter } from "../src/unwind/chain.ts";
import {
  ADDRESS_LOOKUP_TABLE_PROGRAM_ID,
  BPF_LOADER_UPGRADEABLE_ID,
  TSLAX_MINT,
} from "../src/unwind/ids.ts";
import {
  deriveAssetAddress,
  deriveAssociatedTokenAddress,
  deriveEscrowAddress,
  deriveOwnerKeys,
  mainnetNetwork,
} from "../src/unwind/keys.ts";
import type { OwnerKeys } from "../src/unwind/keys.ts";
import { vigilLookupTableEntries } from "../src/unwind/lut.ts";
import type { QuoteClient } from "../src/unwind/quote-client.ts";
import type { SwapInstructions } from "../src/unwind/route.ts";
import { syntheticAddress } from "./helpers.ts";
import { cannedLookupTable, cannedRoute, VIGIL_PROGRAM_ID } from "./unwind-setup.ts";

const encoder = getAddressEncoder();

// ---------------------------------------------------------------- encoders

export function put(data: Uint8Array, offset: number, value: Address): void {
  data.set(encoder.encode(value), offset);
}

export function poolData(keys: OwnerKeys): Uint8Array {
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

export function marginData(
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

export function assetData(pool: Address): Uint8Array {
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

export function tokenData(mint: Address, owner: Address, amount: bigint): Uint8Array {
  const data = new Uint8Array(165);
  put(data, 0, mint);
  put(data, 32, owner);
  new DataView(data.buffer).setBigUint64(64, amount, true);
  return data;
}

export function lutData(authority: Address, addresses: readonly Address[]): Uint8Array {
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

export function headerData(): Uint8Array {
  const data = new Uint8Array(64);
  data[52] = 1;
  return data;
}

export function healthData(debt: bigint, mint: Address, amount: bigint, value: bigint): Uint8Array {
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

export const account = (owner: Address, data: Uint8Array, executable = false): AccountInfo => ({
  lamports: 1_000_000n,
  owner,
  data,
  executable,
});

export function simulation(fields: Partial<SimulationResult>): SimulationResult {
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

export interface World {
  readonly rpc: SolanaRpc;
  readonly accounts: Map<Address, AccountInfo>;
  readonly simulated: string[];
}

export function fakeRpc(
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

export function quotesFor(swap: SwapInstructions): QuoteClient & { calls: string[] } {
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

export const failingWriter: ChainWriter = {
  getSlot: () => Promise.resolve(476_830_000n),
  sendTransaction: () => Promise.reject(new Error("the dry run must not send")),
};

/** A deployed Vigil, a margin account holding 0.06 TSLAx with a 10 USDC debt, and the tables. */
export interface WorldOptions {
  /** `view_health`'s `D`, USDC atoms. Default 10 USDC. */
  readonly debt?: bigint;
  /** The positions of the margin account. Default 0.06 TSLAx. */
  readonly positions?: readonly { mint: Address; amount: bigint }[];
  /** The hedge trader account's data; absent: no account. */
  readonly hedgeTrader?: Uint8Array;
  /** Simulations after `view_health` (index 0); default: the unwind's. */
  readonly simulate?: (
    wire: string,
    addresses: readonly Address[],
    index: number,
  ) => SimulationResult;
}

export async function deployedWorld(
  owner: Address,
  opts: WorldOptions = {},
): Promise<{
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
        escrow: await deriveEscrowAddress(VIGIL_PROGRAM_ID, keys.marginAccount, TSLAX_MINT),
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
      account(
        VIGIL_PROGRAM_ID,
        marginData(keys, opts.positions ?? [{ mint: TSLAX_MINT, amount: 6_000_000n }]),
      ),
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
  if (opts.hedgeTrader !== undefined) {
    accounts.set(keys.hedgeTrader, account(PHOENIX_PROGRAM_ID, opts.hedgeTrader));
  }
  const marginAfter = account(VIGIL_PROGRAM_ID, marginData(keys, []));
  const world = fakeRpc(accounts, (wire, addresses, index) => {
    if (index === 0) {
      return simulation({
        returnData: {
          programId: VIGIL_PROGRAM_ID,
          data: healthData(opts.debt ?? 10_000_000n, TSLAX_MINT, 6_000_000n, 25_600_000n),
        },
      });
    }
    if (opts.simulate !== undefined) {
      return opts.simulate(wire, addresses, index);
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

export interface ThrowawayKey {
  readonly address: Address;
  readonly publicKey: CryptoKey;
  readonly path: string;
}

export async function throwawayKey(directory: string, name: string): Promise<ThrowawayKey> {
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
