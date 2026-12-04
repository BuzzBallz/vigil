/** Asks Jupiter for the swap of a sell-to-repay and assembles the whole transaction. */

import { fetchEncodedAccounts, getAddressDecoder, isWritableRole } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";
import {
  HEADER_ONLY_TRADER_LISTS,
  HAWKEYE_PROGRAM_ID,
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_PROGRAM_ID,
  PROGRAM_ID,
  SPL_TOKEN_2022_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
  SwapRefused,
  VIGIL_LOOKUP_TABLE,
  cashAccounts,
  checkSaleValue,
  checkSwapAccounts,
  checkTokenWrites,
  deriveAsset,
  deriveAssociatedTokenAccount,
  deriveCalendar,
  parseSwap,
  sellToRepayInstructions,
} from "@vigil/client";

import { fetchAccountClock, rpc } from "./chain.ts";
import type { BorrowerState, Collateral } from "./chain.ts";
import { assertNothingPending } from "./send.ts";

const JUPITER = "https://lite-api.jup.ag/swap/v1";
const SLIPPAGE_BPS = 50;
/** The transaction locks at most 64 accounts and Vigil's own instructions take about 35. */
const MAX_SWAP_ACCOUNTS = 24;

async function json(url: string, init?: RequestInit): Promise<unknown> {
  const response = await fetch(url, init);
  if (!response.ok) {
    throw new SwapRefused(`the swap service answered HTTP ${String(response.status)}`);
  }
  return response.json();
}

const USDC_DECIMALS = 6;

/** Every token account the transaction writes, with its owner. */
async function writableTokenAccounts(
  instructions: readonly Instruction[],
): Promise<{ address: Address; owner: Address }[]> {
  const keys = [
    ...new Set(
      instructions
        .flatMap((instruction) => instruction.accounts ?? [])
        .filter((meta) => isWritableRole(meta.role))
        .map((meta) => meta.address),
    ),
  ];
  const accounts = await fetchEncodedAccounts(rpc(), keys);
  return accounts.flatMap((account) =>
    account.exists &&
    (account.programAddress === SPL_TOKEN_PROGRAM_ID ||
      account.programAddress === SPL_TOKEN_2022_PROGRAM_ID) &&
    account.data.length >= 165
      ? [{ address: account.address, owner: getAddressDecoder().decode(account.data, 32) }]
      : [],
  );
}

/** Atoms held by a token account, 0 when it does not exist yet. */
async function balances(first: Address, second: Address): Promise<[bigint, bigint]> {
  const accounts = await fetchEncodedAccounts(rpc(), [first, second]);
  const [a = 0n, b = 0n] = accounts.map((account) =>
    account.exists ? new DataView(Uint8Array.from(account.data).buffer).getBigUint64(64, true) : 0n,
  );
  return [a, b];
}

export interface PreparedSale {
  readonly instructions: readonly Instruction[];
  readonly lookupTables: readonly Address[];
  /** USDC atoms the swap program guarantees. */
  readonly minimum: bigint;
}

export async function prepareSale(
  state: BorrowerState,
  collateral: Collateral,
  amount: bigint,
): Promise<PreparedSale> {
  const { pool, margin, derived } = state;
  if (margin === null) {
    throw new Error("open a margin account first");
  }
  // The floors are built on balances read now: nothing of ours may still be on its way.
  await assertNothingPending();
  const { mint, tokenProgram } = collateral.asset;
  const ownerUsdc = (await deriveAssociatedTokenAccount(derived.owner, pool.usdcMint)).address;
  const query = new URLSearchParams({
    inputMint: mint,
    outputMint: pool.usdcMint,
    amount: amount.toString(),
    slippageBps: String(SLIPPAGE_BPS),
    swapMode: "ExactIn",
    restrictIntermediateTokens: "true",
    maxAccounts: String(MAX_SWAP_ACCOUNTS),
    // Its quotes are not met in simulation (scripts/mainnet/swap.mjs, 4 Dec 2026).
    excludeDexes: "DefiTuna",
  });
  const quote = await json(`${JUPITER}/quote?${query.toString()}`);
  const swap = parseSwap(
    quote,
    await json(`${JUPITER}/swap-instructions`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        quoteResponse: quote,
        userPublicKey: derived.owner,
        wrapAndUnwrapSol: false,
      }),
    }),
    {
      owner: derived.owner,
      source: collateral.source,
      destination: ownerUsdc,
      inputMint: mint,
      outputMint: pool.usdcMint,
      amount,
      slippageBps: SLIPPAGE_BPS,
    },
  );
  checkSwapAccounts(swap, [
    PROGRAM_ID as Address,
    PHOENIX_PROGRAM_ID,
    derived.pool.address,
    derived.marginAccount.address,
    margin.tradeTrader,
    margin.hedgeTrader,
  ]);
  const clock = await fetchAccountClock(derived.owner);
  const valued = clock?.NOW.positions.find((position) => position.mint === mint);
  if (valued === undefined || amount > valued.amountRaw) {
    throw new SwapRefused("the chain gives no value for that many shares");
  }
  checkSaleValue(swap.minimum, (valued.value * amount) / valued.amountRaw);
  const [sharesBefore, usdcBefore] = await balances(collateral.source, ownerUsdc);
  const { value: lamportsBefore } = await rpc().getBalance(derived.owner).send();
  const programId = PROGRAM_ID as Address;
  const [calendar, positions] = await Promise.all([
    deriveCalendar(programId, derived.pool.address),
    Promise.all(
      margin.positions.map(async (position) => ({
        asset: (await deriveAsset(programId, derived.pool.address, position.mint)).address,
        mint: position.mint,
        amount: position.amount,
      })),
    ),
  ]);
  const instructions = sellToRepayInstructions(
    {
      amount,
      shares: {
        account: collateral.source,
        mint,
        tokenProgram,
        decimals: collateral.asset.decimals,
        before: sharesBefore,
      },
      usdc: {
        account: ownerUsdc,
        mint: pool.usdcMint,
        tokenProgram: SPL_TOKEN_PROGRAM_ID,
        decimals: USDC_DECIMALS,
        before: usdcBefore,
      },
      lamportsBefore,
      positionsAfter: positions.filter(
        (position) => position.mint !== mint || position.amount > amount,
      ),
      unwind: {
        owner: derived.owner,
        pool: derived.pool.address,
        marginAccount: derived.marginAccount.address,
        asset: collateral.assetAddress,
        mint,
        destination: collateral.source,
        escrow: collateral.escrow,
        collateralTokenProgram: tokenProgram,
        perpAssetMap: pool.perpAssetMap,
        phoenixGlobalConfig: PHOENIX_GLOBAL_CONFIG,
        calendar: calendar.address,
        hedgeTrader: margin.hedgeTrader,
        hawkeyeProgram: HAWKEYE_PROGRAM_ID,
      },
      cash: cashAccounts({
        owner: derived.owner,
        poolAddress: derived.pool.address,
        pool,
        marginAddress: derived.marginAccount.address,
        margin,
        allowed: state.allowed,
        tradeAuthority: derived.tradeAuthority.address,
        calendar: calendar.address,
        ownerUsdc,
      }),
    },
    swap,
    HEADER_ONLY_TRADER_LISTS,
  );
  checkTokenWrites(await writableTokenAccounts(instructions), {
    owner: derived.owner,
    source: collateral.source,
    destination: ownerUsdc,
  });
  return {
    instructions,
    lookupTables: [VIGIL_LOOKUP_TABLE, ...swap.lookupTables],
    minimum: swap.minimum,
  };
}
