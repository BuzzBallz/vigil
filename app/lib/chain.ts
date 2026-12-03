import {
  address,
  appendTransactionMessageInstructions,
  compileTransaction,
  createSolanaRpc,
  createTransactionMessage,
  fetchEncodedAccount,
  fetchEncodedAccounts,
  getBase64EncodedWireTransaction,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} from "@solana/kit";
import type { Address, Instruction, MaybeEncodedAccount } from "@solana/kit";
import {
  HEADER_ONLY_TRADER_LISTS,
  MAINNET_USDC_MINT,
  PHOENIX_PROGRAM_ID,
  PROGRAM_ID,
  buyingPower,
  decodeAsset,
  decodeMarginAccount,
  decodeLenderPosition,
  decodePool,
  decodeViewCollateral,
  decodeViewHealth,
  deriveAddresses,
  deriveAllowed,
  deriveAssociatedTokenAccount,
  deriveAsset,
  deriveCalendar,
  deriveEscrow,
  deriveTradePhusd,
  deriveLenderPosition,
  deriveMarginAccount,
  derivePool,
  setComputeUnitLimit,
  viewCollateralInstruction,
  viewCollateralUnits,
  viewHealthInstruction,
  viewHealthUnits,
} from "@vigil/client";
import type {
  Asset,
  BuyingPower,
  DerivedAddresses,
  HealthView,
  LenderAccounts,
  LenderPosition,
  MarginAccount,
  Pool,
  Session,
} from "@vigil/client";

export function rpc(): ReturnType<typeof createSolanaRpc> {
  const url = process.env.NEXT_PUBLIC_RPC_URL;
  if (url === undefined) {
    throw new Error("NEXT_PUBLIC_RPC_URL is not set (see app/.env.example)");
  }
  return createSolanaRpc(url);
}
const programId = PROGRAM_ID as Address;

/** A PDA can also exist as a lamport-only system account: only the program's data is decoded. */
function ownedByProgram(
  account: MaybeEncodedAccount,
): account is Extract<MaybeEncodedAccount, { exists: true }> {
  return account.exists && account.programAddress === programId;
}

export interface Fetched<T> {
  readonly address: Address;
  readonly account: T | null;
}

async function fetchDecoded<T>(
  address: Address,
  decode: (data: Uint8Array) => T,
): Promise<Fetched<T>> {
  const encoded = await fetchEncodedAccount(rpc(), address);
  return { address, account: ownedByProgram(encoded) ? decode(encoded.data) : null };
}

export async function fetchPool(): Promise<Fetched<Pool>> {
  const pool = await derivePool(programId, MAINNET_USDC_MINT);
  return fetchDecoded(pool.address, decodePool);
}

export async function fetchMarginAccount(owner: Address): Promise<Fetched<MarginAccount>> {
  const pool = await derivePool(programId, MAINNET_USDC_MINT);
  const margin = await deriveMarginAccount(programId, pool.address, owner);
  return fetchDecoded(margin.address, decodeMarginAccount);
}

/** The listed Asset of each collateral mint (null: not listed), in the order of `mints`. */
export async function fetchAssets(mints: readonly string[]): Promise<Fetched<Asset>[]> {
  const pool = await derivePool(programId, MAINNET_USDC_MINT);
  const derived = await Promise.all(
    mints.map((mint) => deriveAsset(programId, pool.address, address(mint))),
  );
  const encoded = await fetchEncodedAccounts(
    rpc(),
    derived.map((pda) => pda.address),
  );
  return encoded.map((account) => ({
    address: account.address,
    account: ownedByProgram(account) ? decodeAsset(account.data) : null,
  }));
}

/** Simulates a read-only instruction and returns its return data. Nothing is signed or sent. */
async function simulateView(
  name: string,
  feePayer: Address,
  instructions: readonly Instruction[],
): Promise<Uint8Array> {
  const { value: blockhash } = await rpc().getLatestBlockhash().send();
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
    })
    .send();
  const returned = simulation.value.returnData;
  if (simulation.value.err !== null || returned === null) {
    throw new Error(`${name} failed: ${(simulation.value.logs ?? []).slice(-3).join(" | ")}`);
  }
  return Uint8Array.from(atob(returned.data[0]), (c) => c.charCodeAt(0));
}

/** `view_health` of one margin account: as of now, and as if each session were in force. */
export type AccountClock = Readonly<Record<Session | "NOW", HealthView>>;

/** Null: the owner has no margin account, or there is no pool. */
export async function fetchAccountClock(owner: Address): Promise<AccountClock | null> {
  const [{ account: pool, address: poolAddress }, { account: margin, address: marginAddress }] =
    await Promise.all([fetchPool(), fetchMarginAccount(owner)]);
  if (pool === null || margin === null) {
    return null;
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
  const view = async (override: Session | null): Promise<HealthView> =>
    decodeViewHealth(
      await simulateView("view_health", owner, [
        setComputeUnitLimit(viewHealthUnits(positions.length)),
        viewHealthInstruction(
          {
            pool: poolAddress,
            marginAccount: marginAddress,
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
  const [NOW, OPEN, EXTENDED, NIGHT, WEEKEND] = await Promise.all([
    view(null),
    view("OPEN"),
    view("EXTENDED"),
    view("NIGHT"),
    view("WEEKEND"),
  ]);
  return { NOW, OPEN, EXTENDED, NIGHT, WEEKEND };
}

/**
 * Simulates `view_collateral` for the owner's margin account and prices the same positions under
 * the NIGHT and WEEKEND rows. Null: the owner has no margin account.
 */
export async function fetchBuyingPower(owner: Address): Promise<BuyingPower | null> {
  const [{ account: pool }, { account: margin }] = await Promise.all([
    fetchPool(),
    fetchMarginAccount(owner),
  ]);
  if (pool === null || margin === null) {
    return null;
  }
  const mints = margin.positions.map((position) => position.mint);
  const assets = await fetchAssets(mints);
  const listed = assets.map((fetched) => {
    if (fetched.account === null) {
      throw new Error(`asset ${fetched.address} is not listed`);
    }
    return { address: fetched.address, asset: fetched.account };
  });
  const poolPda = await derivePool(programId, MAINNET_USDC_MINT);
  const marginPda = await deriveMarginAccount(programId, poolPda.address, owner);
  const calendar = await deriveCalendar(programId, poolPda.address);
  const view = decodeViewCollateral(
    await simulateView("view_collateral", owner, [
      setComputeUnitLimit(viewCollateralUnits(mints.length)),
      viewCollateralInstruction({
        pool: poolPda.address,
        marginAccount: marginPda.address,
        calendar: calendar.address,
        perpAssetMap: pool.perpAssetMap,
        positions: listed.map((entry) => ({ asset: entry.address, mint: entry.asset.mint })),
      }),
    ]),
  );
  return buyingPower(view, new Map(listed.map((entry) => [entry.asset.mint, entry.asset.weights])));
}

export interface LenderState {
  readonly pool: Pool;
  /** Null until the first `lend`. */
  readonly position: LenderPosition | null;
  readonly usdcAccountExists: boolean;
  readonly accounts: LenderAccounts;
}

/** The pool, the owner's lender position and the accounts `lend` and `redeem` need. Null: no pool. */
export async function fetchLender(owner: Address): Promise<LenderState | null> {
  const { address: poolAddress, account: pool } = await fetchPool();
  if (pool === null) {
    return null;
  }
  const [position, allowed, lenderUsdc] = await Promise.all([
    deriveLenderPosition(programId, poolAddress, owner),
    deriveAllowed(programId, poolAddress, owner),
    deriveAssociatedTokenAccount(owner, pool.usdcMint),
  ]);
  const [lenderPosition, usdcAccount] = await Promise.all([
    fetchDecoded(position.address, decodeLenderPosition),
    fetchEncodedAccount(rpc(), lenderUsdc.address),
  ]);
  return {
    pool,
    position: lenderPosition.account,
    usdcAccountExists: usdcAccount.exists,
    accounts: {
      lender: owner,
      pool: poolAddress,
      lenderPosition: position.address,
      allowed: allowed.address,
      usdcMint: pool.usdcMint,
      usdcVault: pool.usdcVault,
      lenderUsdc: lenderUsdc.address,
    },
  };
}

export interface Collateral {
  readonly assetAddress: Address;
  readonly asset: Asset;
  readonly source: Address;
  readonly escrow: Address;
}

export interface BorrowerState {
  readonly pool: Pool;
  readonly derived: DerivedAddresses;
  readonly allowed: Address;
  readonly tradePhusd: Address;
  /** Null until `open_margin_account`. */
  readonly margin: MarginAccount | null;
  /** Both Phoenix trader accounts exist: `link_phoenix` can run. */
  readonly phoenixReady: boolean;
  /** The listed assets among `mints`, with the owner's source account and the escrow of each. */
  readonly collaterals: readonly Collateral[];
}

/** What the borrower still has to do. Null: no pool. */
export async function fetchBorrower(
  owner: Address,
  mints: readonly string[],
): Promise<BorrowerState | null> {
  const { account: pool } = await fetchPool();
  if (pool === null) {
    return null;
  }
  const derived = await deriveAddresses(programId, pool.usdcMint, owner);
  const [{ account: margin }, traders, allowed, tradePhusd, assets] = await Promise.all([
    fetchMarginAccount(owner),
    fetchEncodedAccounts(rpc(), [derived.tradeTrader.address, derived.hedgeTrader.address]),
    deriveAllowed(programId, derived.pool.address, owner),
    deriveTradePhusd(programId, derived.marginAccount.address),
    fetchAssets(mints),
  ]);
  const collaterals = await Promise.all(
    assets.flatMap((fetched) =>
      fetched.account === null
        ? []
        : [
            (async (asset: Asset): Promise<Collateral> => ({
              assetAddress: fetched.address,
              asset,
              source: (await deriveAssociatedTokenAccount(owner, asset.mint, asset.tokenProgram))
                .address,
              escrow: (await deriveEscrow(programId, derived.marginAccount.address, asset.mint))
                .address,
            }))(fetched.account),
          ],
    ),
  );
  return {
    pool,
    derived,
    allowed: allowed.address,
    tradePhusd: tradePhusd.address,
    margin,
    phoenixReady: traders.every(
      (trader) => trader.exists && trader.programAddress === PHOENIX_PROGRAM_ID,
    ),
    collaterals,
  };
}
