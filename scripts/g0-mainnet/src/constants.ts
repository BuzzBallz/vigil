/**
 * Everything this step pins by hand.
 *
 * The Phoenix addresses and layouts are the ones `crates/phoenix-cpi` pins
 * against the Phoenix SDK; the seeds are the ones of `programs/vigil`. The
 * seeds are additionally pinned by `pda-vectors.json`, which a Rust test of
 * the workspace generates and a Vitest test recomputes.
 */

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";

/** Genesis hash of Solana mainnet-beta. Every command that talks to an RPC checks it. */
export const MAINNET_GENESIS_HASH = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";

/** Circle USDC on mainnet-beta: the mint of the pool PDA seeds. */
export const MAINNET_USDC_MINT: Address = address("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");

/** Phoenix "Eternal", the perp exchange program. */
export const PHOENIX_PROGRAM_ID: Address = address("EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih");
/** Account 1 of every Phoenix instruction. */
export const PHOENIX_LOG_AUTHORITY: Address = address(
  "GdxfTLSsdSY37G6fZoYtdGDSfgFnbT2EmRpuePZxWShS",
);
/** Phoenix global configuration account. */
export const PHOENIX_GLOBAL_CONFIG: Address = address(
  "2zskx2iyCvb6Stg7RBZkt1f6MrF4dpYtMG3yMvKwqtUZ",
);
/** Global trader index header. */
export const GLOBAL_TRADER_INDEX: Address = address("HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK");
/** Active trader buffer header. */
export const ACTIVE_TRADER_BUFFER: Address = address(
  "2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok",
);
/** Phoenix's public onboarder, the key that co-signs activations server-side. */
export const PHOENIX_ONBOARDER: Address = address("EzkM8YbCkBLaCqX2cdxtMyxfTLpKui3mWQWnhe5w2P4Z");
/** Permission account of the public onboarder. */
export const PHOENIX_ONBOARDER_PERMISSION: Address = address(
  "6UCimUpRW2CGh3ESJm3S59c4WcCaVLYcpPPbbrfX2nzr",
);

export const SYSTEM_PROGRAM_ID: Address = address("11111111111111111111111111111111");
export const SPL_TOKEN_PROGRAM_ID: Address = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
export const SPL_TOKEN_2022_PROGRAM_ID: Address = address(
  "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
);
export const ASSOCIATED_TOKEN_PROGRAM_ID: Address = address(
  "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL",
);

/** Seeds of `programs/vigil/src/constants.rs`. */
export const POOL_SEED = "pool";
export const MARGIN_SEED = "margin";
export const TRADE_SEED = "trade";
export const HEDGE_SEED = "hedge";
/** Seed prefix of a Phoenix trader account. */
export const TRADER_SEED = "trader";
/** Vigil only uses the cross account of each authority. */
export const TRADER_PDA_INDEX = 0;
export const TRADER_SUBACCOUNT_INDEX = 0;

/** `max_positions` requested for both accounts (Phoenix's default and maximum). */
export const MAX_POSITIONS = 128;
/** Bounds `link_phoenix` accepts for an account somebody else registered. */
export const MIN_ACCEPTED_MAX_POSITIONS = 32;
export const MAX_ACCEPTED_MAX_POSITIONS = 128;

/** `sha256("global:register_trader")[..8]`. */
export const REGISTER_TRADER_DISCRIMINATOR_HEX = "4bf3e0a701053320";
/**
 * The whole RegisterTrader data: discriminator, u32 max_positions = 128,
 * u32 preference bits = 0, u8 pda_index = 0, u8 subaccount_index = 0.
 */
export const REGISTER_TRADER_DATA_HEX = "4bf3e0a70105332080000000000000000000";
/**
 * The whole SetTraderCapabilitiesDelegated data as Phoenix's API builds it:
 * discriminator `cfaa111535235897`, u32 count = 6, then six (capability id,
 * enabled) byte pairs: 0 PlaceLimitOrder, 1 PlaceMarketOrder,
 * 3 RiskReducingTrade, 2 RiskIncreasingTrade, 4 DepositCollateral,
 * 5 WithdrawCollateral, all enabled. The names are the ones the program logs
 * when the instruction is simulated on mainnet.
 */
export const SET_TRADER_CAPABILITIES_DATA_HEX = "cfaa11153523589706000000000101010301020104010501";

/** Size of a cross trader account with 128 positions. */
export const TRADER_ACCOUNT_SPACE = 5360;
/** The transaction carries two signatures: the fee payer's and the onboarder's. */
export const EXPECTED_SIGNATURE_COUNT = 2;
/** Base fee per signature. No priority fee is added. */
export const LAMPORTS_PER_SIGNATURE = 5000n;
export const EXPECTED_FEE_LAMPORTS = BigInt(EXPECTED_SIGNATURE_COUNT) * LAMPORTS_PER_SIGNATURE;
/**
 * Stated margin on the fee payer's debit: the simulated debit must lie in
 * `[rent + fee, rent + fee + COST_MARGIN_LAMPORTS]`. 10,000 lamports is
 * 0.00001 SOL, the size of the fee itself.
 */
export const COST_MARGIN_LAMPORTS = 10_000n;
/**
 * A second, RPC-independent ceiling on what one registration may debit from
 * the fee payer. The rent of a 5,360-byte account was 27,879,040 lamports on
 * 2026-12-02 and 38,196,480 before the 2026 rent reduction; anything above
 * 0.04 SOL is not this transaction.
 */
export const ABSOLUTE_MAX_DEBIT_LAMPORTS = 40_000_000n;

export const LAMPORTS_PER_SOL = 1_000_000_000n;

/** Paths of the two Phoenix onboarding endpoints, relative to the API base URL. */
export const BUILD_REGISTER_PATH = "/v1/exchange/build-register-ixs";
export const SEND_REGISTER_PATH = "/v1/exchange/send-register-ixs";

/**
 * Sent as `User-Agent`. Deliberately generic: no project, person or machine
 * name leaves this process in a header.
 */
export const HTTP_USER_AGENT = "onboarding-client/1.0";
