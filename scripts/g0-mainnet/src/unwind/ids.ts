/**
 * Fixed addresses and discriminators of the unwind.
 *
 * Vigil's come from `docs/contracts/program-interface.md` and are pinned by
 * `test/unwind-builders.test.ts` against the byte-exact fixture
 * `docs/contracts/fixtures/litesvm-flow.json`. The quote service's route
 * program and its two accepted instructions are pinned by the canned
 * responses under `test/fixtures/unwind/`.
 */

import { address } from "@solana/kit";
import type { Address } from "@solana/kit";

export const COMPUTE_BUDGET_PROGRAM_ID: Address = address(
  "ComputeBudget111111111111111111111111111111",
);
export const INSTRUCTIONS_SYSVAR_ID: Address = address(
  "Sysvar1nstructions1111111111111111111111111",
);
export const SLOT_HASHES_SYSVAR_ID: Address = address(
  "SysvarS1otHashes111111111111111111111111111",
);
export const ADDRESS_LOOKUP_TABLE_PROGRAM_ID: Address = address(
  "AddressLookupTab1e1111111111111111111111111",
);
export const BPF_LOADER_UPGRADEABLE_ID: Address = address(
  "BPFLoaderUpgradeab1e11111111111111111111111",
);

export const EMBER_PROGRAM_ID: Address = address("EMBERpYNE6ehWmXymZZS2skiFmCa9V5dp14e1iduM5qy");
export const EMBER_STATE: Address = address("6ur7v6AXNpnHeEb6xuk7PyezvZ1i5GrgYyWZkNCpzbRz");
export const EMBER_VAULT: Address = address("FKcEb4TdPDTRuMnQDpSEPQBcrm15S73xiUD6Qf8ZLUkq");
export const HAWKEYE_PROGRAM_ID: Address = address("RiSeVw3ZjNfsaXPRb4mgaqYaEEt41pNNJoDvVh7pgQj");

/** Mainnet-only Phoenix accounts (`crates/phoenix-cpi/src/ids.rs`, module `mainnet`). */
export const MAINNET_PHUSD_MINT: Address = address("PhUsd11YkbjSaWjFncfAAmatntsjx3MgDR9B6g1ks3A");
export const MAINNET_PHUSD_GLOBAL_VAULT: Address = address(
  "csZXgw2G58hbiWc9ndxaxrQVYVvqdXgQzYLuznEzHJu",
);
export const MAINNET_PERP_ASSET_MAP: Address = address(
  "2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC",
);
export const MAINNET_WITHDRAW_QUEUE: Address = address(
  "3c3NTwpg7yW91FxijkHBXwVH1xUifun3Z8TC5eW5Si3K",
);

/** TSLAx, the launch's collateral (Token-2022, 8 decimals). */
export const TSLAX_MINT: Address = address("XsDoVfqeBukxuZHWhdvWHBhgEHjGNst4MLodqsJHzoB");

/** Anchor discriminators, `sha256("global:<name>")[..8]`, as the IDL lists them. */
export const DISCRIMINATORS = {
  beginUnwind: "36068a839b2a8a6d",
  endUnwind: "40bd304c5e6f9756",
  repay: "ea674352d0eadba6",
  viewHealth: "2b5e2fde55a5e2b0",
  withdrawFromHedge: "38ab0bc2d06e828e",
  sweep: "2817eaaf0e3d9ab1",
} as const;

/** `RepaySource::Wallet`, Borsh enum index 0. */
export const REPAY_SOURCE_WALLET = 0;

/** The quote service's swap program (Jupiter v6). */
export const ROUTE_PROGRAM_ID: Address = address("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");

/**
 * The two route instructions whose arguments end with
 * `in_amount: u64, quoted_out_amount: u64, slippage_bps: u16, platform_fee_bps: u8`
 * (`sha256("global:route")[..8]` and `sha256("global:shared_accounts_route")[..8]`).
 * Any other instruction of the route program (exact-out, token ledger, v2) is refused:
 * its arguments are not read here, so its minimum could not be checked.
 */
export const ROUTE_DISCRIMINATORS = {
  route: "e517cb977ae3ad2a",
  sharedAccountsRoute: "c1209b3341d69c81",
} as const;

/** Per-transaction account-lock limit of legacy and v0 transactions (Agave, read 3 Dec 2026). */
export const MAX_LOCKED_ACCOUNTS = 64;
/** Wire size limit of a legacy or v0 transaction. */
export const MAX_TRANSACTION_BYTES = 1232;
/** The compute-unit ceiling of one transaction. */
export const MAX_COMPUTE_UNITS = 1_400_000;

/** The public quote service measured on 3 Dec 2026 (no key needed). */
export const DEFAULT_QUOTE_API_BASE_URL = "https://lite-api.jup.ag/swap/v1";
