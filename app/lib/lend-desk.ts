/**
 * What the Lend page reads: the pool, and the connected wallet's position in it. One request, at
 * the commitment a step is shown confirmed at, so the figures read after a lend are the new ones.
 * Nothing here is signed or sent.
 */

import { fetchEncodedAccounts } from "@solana/kit";
import type { Address, MaybeEncodedAccount } from "@solana/kit";
import {
  MAINNET_USDC_MINT,
  PROGRAM_ID,
  atomsForRedeem,
  borrowRateBps,
  decodeLenderPosition,
  decodePool,
  deriveAllowed,
  deriveAssociatedTokenAccount,
  deriveLenderPosition,
  derivePool,
  lendHeadroom,
  utilisation,
} from "@vigil/client";
import type { LenderAccounts, Pool } from "@vigil/client";

import { lenderAccounts, rpc } from "./chain.ts";
import { tokenBalance } from "./desk.ts";

const programId = PROGRAM_ID as Address;

/** The pool's headline figures, plain enough to cross from the server to the page. */
export interface PoolFigures {
  /** Debt over cash plus debt, in basis points. */
  readonly utilisationBps: number;
  /** Per year, in basis points. */
  readonly borrowRateBps: number;
  /** USDC atoms that can still be lent under the cap. */
  readonly headroom: bigint;
  /** USDC atoms in the pool: what can be redeemed or borrowed now. */
  readonly cash: bigint;
  readonly cap: bigint;
  readonly guarded: boolean;
  readonly depositsPaused: boolean;
}

export function poolFigures(pool: Pool): PoolFigures {
  return {
    utilisationBps: Number(utilisation(pool.ledger) / 10n ** 14n),
    borrowRateBps: Number(borrowRateBps(pool)),
    headroom: lendHeadroom(pool),
    cash: pool.ledger.cash,
    cap: pool.lending.maxTotalLent,
    guarded: pool.guarded,
    depositsPaused: pool.depositsPaused,
  };
}

export interface LenderRead {
  /** The accounts `lend` and `redeem` name for this wallet. */
  readonly accounts: LenderAccounts;
  readonly shares: bigint;
  /** USDC atoms the shares redeem for now. */
  readonly worth: bigint;
  /** USDC atoms in the wallet. Null: no USDC token account. */
  readonly walletUsdc: bigint | null;
  /** The wallet's `Allowed` account exists: a guarded pool lets it lend. */
  readonly allowlisted: boolean;
}

export interface LendDeskState {
  readonly pool: Pool;
  readonly figures: PoolFigures;
  /** Null: no wallet is connected. */
  readonly lender: LenderRead | null;
}

const owned = (
  account: MaybeEncodedAccount | undefined,
): account is Extract<MaybeEncodedAccount, { exists: true }> =>
  account?.exists === true && account.programAddress === programId;

/** Null: there is no pool. `owner` null: the pool alone. */
export async function fetchLendDesk(owner: Address | null): Promise<LendDeskState | null> {
  const poolAddress = (await derivePool(programId, MAINNET_USDC_MINT)).address;
  const mine =
    owner === null
      ? []
      : (
          await Promise.all([
            deriveLenderPosition(programId, poolAddress, owner),
            deriveAllowed(programId, poolAddress, owner),
            deriveAssociatedTokenAccount(owner, MAINNET_USDC_MINT),
          ])
        ).map((pda) => pda.address);
  const [poolAccount, position, allowed, usdc] = await fetchEncodedAccounts(
    rpc(),
    [poolAddress, ...mine],
    { commitment: "confirmed" },
  );
  if (!owned(poolAccount)) {
    return null;
  }
  const pool = decodePool(poolAccount.data);
  const figures = poolFigures(pool);
  if (owner === null) {
    return { pool, figures, lender: null };
  }
  const shares = owned(position) ? decodeLenderPosition(position.data).shares : 0n;
  return {
    pool,
    figures,
    lender: {
      accounts: await lenderAccounts(owner, poolAddress, pool),
      shares,
      worth: atomsForRedeem(pool.ledger, shares),
      walletUsdc: tokenBalance(usdc),
      allowlisted: owned(allowed),
    },
  };
}

/** Why lending or redeeming cannot run for this wallet, whatever the amount. Null: it can. */
export function lendGates(state: LendDeskState): {
  readonly lend: string | null;
  readonly redeem: string | null;
} {
  const { pool, lender } = state;
  if (lender === null) {
    const connect = "Connect a wallet to lend or redeem.";
    return { lend: connect, redeem: connect };
  }
  const noAccount =
    lender.walletUsdc === null
      ? "Your wallet has no USDC token account: lend and redeem need one."
      : null;
  return {
    lend:
      (pool.guarded && !lender.allowlisted
        ? "This wallet is not on the pool's allowlist: while the launch is guarded, only an allowed wallet can lend."
        : null) ??
      (pool.depositsPaused ? "Deposits are paused on the pool." : null) ??
      noAccount,
    // The allowlist and the cap never stop a redemption.
    redeem: (lender.shares === 0n ? "You hold no share of the pool." : null) ?? noAccount,
  };
}
