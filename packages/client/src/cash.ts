import { address } from "@solana/kit";
import type { Address } from "@solana/kit";

import {
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_LOG_AUTHORITY,
  PHOENIX_PROGRAM_ID,
  SPL_TOKEN_PROGRAM_ID,
} from "../../../scripts/g0-mainnet/src/constants.ts";
import type { MarginAccount, Pool } from "./accounts.ts";
import type { CashAccounts, TraderLists } from "./instructions.ts";

export const EMBER_PROGRAM_ID = address("EMBERpYNE6ehWmXymZZS2skiFmCa9V5dp14e1iduM5qy");
export const EMBER_STATE = address("6ur7v6AXNpnHeEb6xuk7PyezvZ1i5GrgYyWZkNCpzbRz");
export const EMBER_VAULT = address("FKcEb4TdPDTRuMnQDpSEPQBcrm15S73xiUD6Qf8ZLUkq");
export const HAWKEYE_PROGRAM_ID = address("RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj");
const GLOBAL_TRADER_INDEX_HEADER = address("HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK");
const ACTIVE_TRADER_BUFFER_HEADER = address("2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok");

/** shortcut: headers only (one header each on mainnet today), read the header's arena count when Phoenix adds arenas. */
export const HEADER_ONLY_TRADER_LISTS: TraderLists = {
  globalTraderIndex: [GLOBAL_TRADER_INDEX_HEADER],
  activeTraderBuffer: [ACTIVE_TRADER_BUFFER_HEADER],
};

export interface CashInputs {
  readonly owner: Address;
  readonly poolAddress: Address;
  readonly pool: Pool;
  readonly marginAddress: Address;
  readonly margin: MarginAccount;
  readonly allowed: Address;
  readonly tradeAuthority: Address;
  readonly calendar: Address;
  /** The owner's USDC token account (the destination of `repay`'s source, unused by `borrow`). */
  readonly ownerUsdc: Address;
}

/** The accounts 0 to 24 shared by borrow, repay and withdraw_from_trade. */
export function cashAccounts(inputs: CashInputs): CashAccounts {
  const { pool, margin } = inputs;
  return {
    owner: inputs.owner,
    pool: inputs.poolAddress,
    marginAccount: inputs.marginAddress,
    allowed: inputs.allowed,
    tradeAuthority: inputs.tradeAuthority,
    ownerUsdc: inputs.ownerUsdc,
    cash: {
      usdcMint: pool.usdcMint,
      phusdMint: pool.phusdMint,
      usdcVault: pool.usdcVault,
      phusdTransit: pool.phusdTransit,
      tradePhusd: margin.tradePhusd,
      tradeTrader: margin.tradeTrader,
      emberProgram: EMBER_PROGRAM_ID,
      emberState: EMBER_STATE,
      emberVault: EMBER_VAULT,
      phoenixProgram: PHOENIX_PROGRAM_ID,
      phoenixLogAuthority: PHOENIX_LOG_AUTHORITY,
      phoenixGlobalConfig: PHOENIX_GLOBAL_CONFIG,
      phoenixGlobalVault: pool.phoenixGlobalVault,
      perpAssetMap: pool.perpAssetMap,
      withdrawQueue: pool.withdrawQueue,
      tokenProgram: SPL_TOKEN_PROGRAM_ID,
    },
    calendar: inputs.calendar,
    hedgeTrader: margin.hedgeTrader,
    hawkeyeProgram: HAWKEYE_PROGRAM_ID,
  };
}
