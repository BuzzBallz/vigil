import { lendHeadroom } from "@vigil/client";

import { fetchAssets, fetchPool } from "./chain.ts";
import { formatUsd } from "./format.ts";
import { readMainnetTransactions } from "./mainnet-receipts.ts";
import type { MainnetTransaction } from "./mainnet-receipts.ts";
import { riskParams } from "./risk-params.ts";

export interface LaunchFigures {
  readonly lent: string;
  readonly borrowed: string;
  readonly escrowed: readonly { readonly token: string; readonly amount: string }[];
  readonly transactions: readonly MainnetTransaction[];
}

const WAD = 10n ** 18n;

function tokens(raw: bigint, decimals: number): string {
  const unit = 10n ** BigInt(decimals);
  const cents = ((raw % unit) * 10_000n) / unit;
  return `${(raw / unit).toLocaleString("en-US")}.${cents.toString().padStart(4, "0")}`;
}

/** What the pool holds now and what ran on mainnet. Null: the pool cannot be read, say so. */
export async function loadLaunch(): Promise<LaunchFigures | null> {
  try {
    const { account: pool } = await fetchPool();
    if (pool === null) return null;
    const listed = riskParams.hashed.assets.filter((asset) => asset.listed === "true");
    const [assets, transactions] = await Promise.all([
      fetchAssets(listed.map((asset) => asset.mint)),
      readMainnetTransactions(),
    ]);
    const { ledger, lending } = pool;
    return {
      lent: formatUsd(lending.maxTotalLent - lendHeadroom(pool)),
      borrowed: formatUsd((ledger.totalDebtShares * ledger.borrowIndex) / WAD),
      escrowed: listed.flatMap((asset, index) => {
        const account = assets[index]?.account;
        return account === null || account === undefined
          ? []
          : [{ token: asset.token, amount: tokens(account.totalEscrowedRaw, account.decimals) }];
      }),
      transactions,
    };
  } catch {
    // An unreachable cluster must not blank the page: the panel shows "not available".
    return null;
  }
}
