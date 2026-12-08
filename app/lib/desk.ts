/**
 * What the Borrow terminal reads, in two tiers.
 *
 * `fetchDeskAccount`: the account's structure and the program's own views (a handful of calls, on
 * load, after each confirmation and once a minute). `fetchDeskLive`: the two Phoenix trader
 * accounts and the marks of the markets in play (two or three calls, every few seconds).
 * Everything is a read or a simulation: nothing here is signed or sent.
 */

import {
  appendTransactionMessageInstructions,
  compileTransaction,
  createTransactionMessage,
  fetchEncodedAccounts,
  getBase64EncodedWireTransaction,
  getBase64Encoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction, MaybeEncodedAccount } from "@solana/kit";
import {
  HEADER_ONLY_TRADER_LISTS,
  MAINNET_USDC_MINT,
  PERP_MAP_ENTRY_LEN,
  PERP_MAP_HEADER_LEN,
  PHOENIX_PROGRAM_ID,
  PROGRAM_ID,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  VIGIL_LOOKUP_TABLE,
  decodeAsset,
  decodeMarginAccount,
  decodePerpMarket,
  decodePool,
  decodeViewHealth,
  deriveAddresses,
  deriveAllowed,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  perpEntryOffset,
  setComputeUnitLimit,
  viewHealthInstruction,
  viewHealthUnits,
} from "@vigil/client";
import type { HealthView, Session } from "@vigil/client";
import { address } from "@solana/kit";

import { assembleBorrower, fetchAssets, fetchPool, rpc } from "./chain.ts";
import type { BorrowerState } from "./chain.ts";
import { decodeLeverageTiers } from "./leverage.ts";
import type { DeskMarket } from "./leverage.ts";
import {
  decodeTrader,
  decodeViewMargin,
  perpEntryAssetId,
  viewMarginInstruction,
  viewMarginUnits,
} from "./phoenix-trader.ts";
import type { TraderAccount, TraderMargin } from "./phoenix-trader.ts";
import { tokenOf } from "./tokens.ts";

const programId = PROGRAM_ID as Address;
const LOOKUP_TABLE_PROGRAM = "AddressLookupTab1e1111111111111111111111111";
const TOKEN_AMOUNT_OFFSET = 64;
/** A lookup table that was never deactivated carries the largest slot there. */
const NEVER_DEACTIVATED = 0xffff_ffff_ffff_ffffn;
/**
 * A step is shown confirmed at this commitment, so the figures are read at it too: read at the
 * cluster's default (finalized), they would still be the ones from before the transaction.
 */
const READ = { commitment: "confirmed" } as const;

type Existing = Extract<MaybeEncodedAccount, { exists: true }>;

const ownedBy = (account: MaybeEncodedAccount | undefined, owner: string): account is Existing =>
  account?.exists === true && account.programAddress === owner;

/** The balance of a token account read from its bytes. Null: there is no such token account. */
export function tokenBalance(account: MaybeEncodedAccount | undefined): bigint | null {
  if (!ownedBy(account, SPL_TOKEN_PROGRAM_ID) && !ownedBy(account, SPL_TOKEN_2022_PROGRAM_ID)) {
    return null;
  }
  if (account.data.length < TOKEN_AMOUNT_OFFSET + 8) {
    return null;
  }
  const bytes = Uint8Array.from(account.data.slice(TOKEN_AMOUNT_OFFSET, TOKEN_AMOUNT_OFFSET + 8));
  return new DataView(bytes.buffer).getBigUint64(0, true);
}

/** A sale needs the program's lookup table: it must exist and not be on its way out. */
export function lookupTableOpen(account: MaybeEncodedAccount | undefined): boolean {
  if (!ownedBy(account, LOOKUP_TABLE_PROGRAM) || account.data.length < 12) {
    return false;
  }
  const bytes = Uint8Array.from(account.data.slice(4, 12));
  return new DataView(bytes.buffer).getBigUint64(0, true) === NEVER_DEACTIVATED;
}

type Blockhash = Awaited<
  ReturnType<ReturnType<ReturnType<typeof rpc>["getLatestBlockhash"]>["send"]>
>["value"];

/** Simulates read-only instructions and returns their return data. Nothing is signed or sent. */
async function simulate(
  name: string,
  feePayer: Address,
  blockhash: Blockhash,
  instructions: readonly Instruction[],
): Promise<Uint8Array> {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  const simulation = await rpc()
    .simulateTransaction(getBase64EncodedWireTransaction(compileTransaction(message)), {
      encoding: "base64",
      sigVerify: false,
      replaceRecentBlockhash: true,
      ...READ,
    })
    .send();
  const returned = simulation.value.returnData;
  if (simulation.value.err !== null || returned === null) {
    throw new Error(`${name} failed: ${(simulation.value.logs ?? []).slice(-3).join(" | ")}`);
  }
  return Uint8Array.from(getBase64Encoder().encode(returned.data[0]));
}

export interface DeskHealth {
  /** `view_health` as of now. */
  readonly now: HealthView;
  /** The same account priced as if the next session were in force. Null: the calendar is silent. */
  readonly next: HealthView | null;
}

export interface DeskAccount {
  readonly borrower: BorrowerState;
  /** The owner's `Allowed` account exists: a guarded pool lets this wallet in. */
  readonly allowlisted: boolean;
  readonly lookupTableOpen: boolean;
  /** USDC atoms in the wallet. Null: no USDC token account. */
  readonly walletUsdc: bigint | null;
  /** Raw units in the wallet, by collateral mint. Missing: no token account for that mint. */
  readonly walletTokens: Readonly<Record<string, bigint>>;
  /** Null: no margin account. */
  readonly health: DeskHealth | null;
  /** Phoenix's own margin view of the trading account. Null: no trading account yet. */
  readonly tradeMargin: TraderMargin | null;
  /** Milliseconds, the browser's clock. */
  readonly readAt: number;
}

/** Null: there is no pool. */
export async function fetchDeskAccount(
  owner: Address,
  mints: readonly string[],
): Promise<DeskAccount | null> {
  // Every address below follows from the program, the USDC mint and the owner.
  const derived = await deriveAddresses(programId, MAINNET_USDC_MINT, owner);
  const poolAddress = derived.pool.address;
  const [allowed, ownerUsdc, assetAddresses] = await Promise.all([
    deriveAllowed(programId, poolAddress, owner),
    deriveAssociatedTokenAccount(owner, MAINNET_USDC_MINT),
    Promise.all(mints.map((mint) => deriveAsset(programId, poolAddress, address(mint)))),
  ]);
  const fixed = [
    poolAddress,
    derived.marginAccount.address,
    allowed.address,
    derived.tradeTrader.address,
    derived.hedgeTrader.address,
    VIGIL_LOOKUP_TABLE,
    ownerUsdc.address,
  ];
  const [read, { value: blockhash }] = await Promise.all([
    fetchEncodedAccounts(rpc(), [...fixed, ...assetAddresses.map((pda) => pda.address)], READ),
    rpc().getLatestBlockhash(READ).send(),
  ]);
  const [poolAccount, marginAccount, allowedAccount, tradeTrader, hedgeTrader, table, usdc] = read;
  if (!ownedBy(poolAccount, programId)) {
    return null;
  }
  const pool = decodePool(poolAccount.data);
  if (pool.usdcMint !== MAINNET_USDC_MINT) {
    throw new Error("the pool at this address does not hold mainnet USDC");
  }
  const margin = ownedBy(marginAccount, programId) ? decodeMarginAccount(marginAccount.data) : null;
  const borrower = await assembleBorrower({
    pool,
    derived,
    margin,
    phoenixReady:
      ownedBy(tradeTrader, PHOENIX_PROGRAM_ID) && ownedBy(hedgeTrader, PHOENIX_PROGRAM_ID),
    assets: read.slice(fixed.length).map((account) => ({
      address: account.address,
      account: ownedBy(account, programId) ? decodeAsset(account.data) : null,
    })),
  });

  const view = async (override: Session | null): Promise<HealthView> => {
    if (margin === null) {
      throw new Error("view_health needs a margin account");
    }
    const [calendar, positions] = await Promise.all([
      deriveCalendar(programId, poolAddress),
      Promise.all(
        margin.positions.map(async ({ mint }) => ({
          asset: (await deriveAsset(programId, poolAddress, mint)).address,
          mint,
        })),
      ),
    ]);
    return decodeViewHealth(
      await simulate("view_health", owner, blockhash, [
        setComputeUnitLimit(viewHealthUnits(positions.length)),
        viewHealthInstruction(
          {
            pool: poolAddress,
            marginAccount: derived.marginAccount.address,
            perpAssetMap: pool.perpAssetMap,
            calendar: calendar.address,
            hedgeTrader: margin.hedgeTrader,
            positions,
            lists: margin.linked ? HEADER_ONLY_TRADER_LISTS : null,
          },
          override,
        ),
      ]),
    );
  };
  const health = async (): Promise<DeskHealth | null> => {
    if (margin === null) {
      return null;
    }
    const now = await view(null);
    return { now, next: now.nextSession === null ? null : await view(now.nextSession) };
  };
  const tradeMargin = async (): Promise<TraderMargin | null> => {
    if (!ownedBy(tradeTrader, PHOENIX_PROGRAM_ID)) {
      return null;
    }
    const held = decodeTrader(tradeTrader.data).positions.length;
    return decodeViewMargin(
      await simulate("view_margin", owner, blockhash, [
        setComputeUnitLimit(viewMarginUnits(held)),
        viewMarginInstruction(pool.perpAssetMap, tradeTrader.address, HEADER_ONLY_TRADER_LISTS),
      ]),
    );
  };
  const [sources, healthNow, marginNow] = await Promise.all([
    borrower.collaterals.length === 0
      ? []
      : fetchEncodedAccounts(
          rpc(),
          borrower.collaterals.map((collateral) => collateral.source),
          READ,
        ),
    health(),
    tradeMargin(),
  ]);
  const walletTokens: Record<string, bigint> = {};
  for (const [index, collateral] of borrower.collaterals.entries()) {
    const balance = tokenBalance(sources[index]);
    if (balance !== null) {
      walletTokens[collateral.asset.mint] = balance;
    }
  }
  return {
    borrower,
    allowlisted: ownedBy(allowedAccount, programId),
    lookupTableOpen: lookupTableOpen(table),
    walletUsdc: tokenBalance(usdc),
    walletTokens,
    health: healthNow,
    tradeMargin: marginNow,
    readAt: Date.now(),
  };
}

/** A perp market by its index in Phoenix's map, with its leverage tiers. Null: not a live perp. */
export type Markets = Readonly<Record<number, DeskMarket | null>>;

const headers = new Map<string, Promise<Uint8Array>>();

async function mapSlice(
  perpAssetMap: Address,
  offset: number,
  length: number,
): Promise<Uint8Array> {
  const { value } = await rpc()
    .getAccountInfo(perpAssetMap, { encoding: "base64", dataSlice: { offset, length }, ...READ })
    .send();
  if (value === null) {
    throw new Error("the perp asset map account does not exist");
  }
  return Uint8Array.from(getBase64Encoder().encode(value.data[0]));
}

/** The map is 1.6 MB: its header is read once, then one entry per market. */
export async function fetchMarkets(
  perpAssetMap: Address,
  indexes: readonly number[],
): Promise<Markets> {
  const unique = [...new Set(indexes)];
  if (unique.length === 0) {
    return {};
  }
  let header = headers.get(perpAssetMap);
  if (header === undefined) {
    header = mapSlice(perpAssetMap, 0, PERP_MAP_HEADER_LEN);
    headers.set(perpAssetMap, header);
    // A failed read is not kept: the next refresh asks again.
    header.catch(() => headers.delete(perpAssetMap));
  }
  const [head, entries] = await Promise.all([
    header,
    Promise.all(
      unique.map((index) => mapSlice(perpAssetMap, perpEntryOffset(index), PERP_MAP_ENTRY_LEN)),
    ),
  ]);
  const markets: Record<number, DeskMarket | null> = {};
  for (const [position, index] of unique.entries()) {
    const entry = entries[position];
    markets[index] = entry === undefined ? null : marketOf(head, entry, index);
  }
  return markets;
}

/** Null rather than a guess: a slot that is not a live perp, or not the asset the index names. */
export function marketOf(header: Uint8Array, entry: Uint8Array, index: number): DeskMarket | null {
  if (entry.length !== PERP_MAP_ENTRY_LEN || perpEntryAssetId(entry) !== index) {
    return null;
  }
  try {
    return { ...decodePerpMarket(header, entry), leverageTiers: decodeLeverageTiers(entry) };
  } catch (error: unknown) {
    if (error instanceof RangeError) {
      return null;
    }
    throw error;
  }
}

export interface DeskLive {
  /** Null: the account does not exist on Phoenix. */
  readonly trade: TraderAccount | null;
  readonly hedge: TraderAccount | null;
  readonly markets: Markets;
  readonly readAt: number;
}

/** The two trader accounts, and the mark of every market they hold or `indexes` names. */
export async function fetchDeskLive(
  perpAssetMap: Address,
  traders: { readonly trade: Address; readonly hedge: Address },
  indexes: readonly number[],
): Promise<DeskLive> {
  const [tradeAccount, hedgeAccount] = await fetchEncodedAccounts(
    rpc(),
    [traders.trade, traders.hedge],
    READ,
  );
  const trade = ownedBy(tradeAccount, PHOENIX_PROGRAM_ID) ? decodeTrader(tradeAccount.data) : null;
  const hedge = ownedBy(hedgeAccount, PHOENIX_PROGRAM_ID) ? decodeTrader(hedgeAccount.data) : null;
  const held = [...(trade?.positions ?? []), ...(hedge?.positions ?? [])].map(
    (position) => position.assetId,
  );
  return {
    trade,
    hedge,
    markets: await fetchMarkets(perpAssetMap, [...indexes, ...held]),
    readAt: Date.now(),
  };
}

/** One listed collateral token and the Phoenix market that prices its perp. */
export interface ListedMarket {
  readonly mint: string;
  readonly token: string;
  readonly decimals: number;
  readonly perpAssetIndex: number;
}

/** What the terminal shows before any wallet connects: the listed tokens and where their marks are. */
export interface DeskListing {
  readonly perpAssetMap: Address;
  readonly markets: readonly ListedMarket[];
}

export const listedMarket = (asset: {
  readonly mint: string;
  readonly decimals: number;
  readonly perp: { readonly perpAssetIndex: number };
}): ListedMarket => ({
  mint: asset.mint,
  token: tokenOf(asset.mint),
  decimals: asset.decimals,
  perpAssetIndex: asset.perp.perpAssetIndex,
});

/** The listed assets among `mints`, as the pool has them on chain. Null: there is no pool. */
export async function fetchListing(mints: readonly string[]): Promise<DeskListing | null> {
  const [{ account: pool }, assets] = await Promise.all([fetchPool(), fetchAssets(mints)]);
  if (pool === null) {
    return null;
  }
  return {
    perpAssetMap: pool.perpAssetMap,
    markets: assets.flatMap(({ account }) => (account === null ? [] : [listedMarket(account)])),
  };
}
