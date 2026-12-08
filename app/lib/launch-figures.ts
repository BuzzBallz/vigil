import { lendHeadroom } from "@vigil/client";

import { fetchAssets, fetchPool } from "./chain.ts";
import { formatTokens, formatUsd } from "./format.ts";
import { readMainnetTransactions } from "./mainnet-receipts.ts";
import type { MainnetTransaction } from "./mainnet-receipts.ts";
import { riskParams } from "./risk-params.ts";

export interface LaunchFigures {
  readonly lent: string;
  readonly borrowed: string;
  readonly escrowed: readonly { readonly token: string; readonly amount: string }[];
  /** The launch's first lend, deposit and borrow, as their receipts record them. */
  readonly recorded: RecordedLaunch;
  readonly transactions: readonly MainnetTransaction[];
}

export interface RecordedLaunch {
  readonly lent: string | null;
  readonly posted: string | null;
  readonly borrowed: string | null;
}

/** The pool is empty since the exit, so the page also says what the launch moved. Null: no such receipt. */
export function recordedLaunch(transactions: readonly MainnetTransaction[]): RecordedLaunch {
  const first = (label: string): string | null =>
    transactions.find((entry) => entry.label === label)?.amount ?? null;
  return { lent: first("lend"), posted: first("deposit"), borrowed: first("borrow") };
}

const WAD = 10n ** 18n;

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
          : [
              {
                token: asset.token,
                amount: formatTokens(account.totalEscrowedRaw, account.decimals),
              },
            ];
      }),
      recorded: recordedLaunch(transactions),
      transactions,
    };
  } catch {
    // An unreachable cluster must not blank the page: the panel shows "not available".
    return null;
  }
}
