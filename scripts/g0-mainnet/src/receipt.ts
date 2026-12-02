/**
 * The receipt of one registration: what was sent, where it landed and what
 * the trader account looks like afterwards.
 *
 * Everything in it is public chain data or a public API answer. It holds no
 * key, no keypair path and no RPC URL (an RPC URL can carry an API key).
 * `status` re-reads the same accounts from the chain, so a receipt can be
 * checked without trusting it.
 */

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import type { Address } from "@solana/kit";

import { MAINNET_GENESIS_HASH } from "./constants.ts";
import { ReceiptError } from "./errors.ts";
import type { DerivedAddresses, Role } from "./pda.ts";
import { addressesOfRole } from "./pda.ts";
import type { BuildRegisterResponse, SendRegisterResponse } from "./phoenix-api.ts";
import type { Commitment, ConfirmedTransaction } from "./rpc.ts";
import type { SimulationReport } from "./simulation.ts";
import { traderHeaderToJson } from "./trader-header.ts";
import type { TraderHeader, TraderHeaderJson } from "./trader-header.ts";

export const RECEIPT_SCHEMA = "vigil.g0-mainnet.register-receipt/1";

export interface ReceiptInput {
  readonly writtenAt: Date;
  readonly role: Role;
  readonly derived: DerivedAddresses;
  readonly feePayer: Address;
  readonly apiBaseUrl: string;
  readonly buildResponse: BuildRegisterResponse;
  /** `null` when the request failed after Phoenix had forwarded the transaction. */
  readonly sendResponse: SendRegisterResponse | null;
  readonly messageSha256: string;
  readonly signature: string;
  readonly confirmationStatus: Commitment;
  readonly transaction: ConfirmedTransaction;
  readonly simulation: SimulationReport;
  readonly traderAfter: {
    readonly slot: number;
    readonly lamports: bigint;
    readonly dataLength: number;
    readonly header: TraderHeader;
    /** Empty when the account is the one `link_phoenix` will accept. */
    readonly problems: readonly string[];
  };
}

export interface Receipt {
  readonly schema: typeof RECEIPT_SCHEMA;
  readonly writtenAt: string;
  readonly cluster: "mainnet-beta";
  readonly genesisHash: string;
  readonly role: Role;
  readonly addresses: {
    readonly programId: string;
    readonly usdcMint: string;
    readonly owner: string;
    readonly pool: string;
    readonly marginAccount: string;
    readonly authority: string;
    readonly authorityBump: number;
    readonly traderAccount: string;
    readonly feePayer: string;
  };
  readonly transaction: {
    readonly signature: string;
    readonly slot: number;
    readonly blockTime: number | null;
    readonly confirmationStatus: Commitment;
    readonly messageSha256: string;
    readonly feeLamports: string;
    readonly feePayerDebitLamports: string | null;
    readonly computeUnitsConsumed: number | null;
  };
  readonly simulationBeforeSigning: {
    readonly slot: number;
    readonly feePayerDebitLamports: string;
    readonly unitsConsumed: number | null;
  };
  readonly traderAccountAfter: {
    readonly readAtSlot: number;
    readonly lamports: string;
    readonly dataLength: number;
    readonly header: TraderHeaderJson;
    readonly problems: readonly string[];
  };
  readonly phoenixApi: {
    readonly baseUrl: string;
    readonly buildRegisterIxsResponse: BuildRegisterResponse;
    readonly sendRegisterIxsResponse: SendRegisterResponse | null;
  };
}

/** The fee payer's debit as the confirmed transaction's own balances show it. */
function confirmedDebit(transaction: ConfirmedTransaction, feePayer: Address): bigint | null {
  const index = transaction.accountKeys.indexOf(feePayer);
  const before = transaction.preBalances[index];
  const after = transaction.postBalances[index];
  return index === -1 || before === undefined || after === undefined ? null : before - after;
}

export function buildReceipt(input: ReceiptInput): Receipt {
  const { authority, trader } = addressesOfRole(input.derived, input.role);
  const debit = confirmedDebit(input.transaction, input.feePayer);
  return {
    schema: RECEIPT_SCHEMA,
    writtenAt: input.writtenAt.toISOString(),
    cluster: "mainnet-beta",
    genesisHash: MAINNET_GENESIS_HASH,
    role: input.role,
    addresses: {
      programId: input.derived.programId,
      usdcMint: input.derived.usdcMint,
      owner: input.derived.owner,
      pool: input.derived.pool.address,
      marginAccount: input.derived.marginAccount.address,
      authority: authority.address,
      authorityBump: authority.bump,
      traderAccount: trader.address,
      feePayer: input.feePayer,
    },
    transaction: {
      signature: input.signature,
      slot: input.transaction.slot,
      blockTime: input.transaction.blockTime ?? null,
      confirmationStatus: input.confirmationStatus,
      messageSha256: input.messageSha256,
      feeLamports: input.transaction.fee.toString(),
      feePayerDebitLamports: debit === null ? null : debit.toString(),
      computeUnitsConsumed: input.transaction.computeUnitsConsumed ?? null,
    },
    simulationBeforeSigning: {
      slot: input.simulation.slot,
      feePayerDebitLamports: input.simulation.feePayerDebit.toString(),
      unitsConsumed: input.simulation.unitsConsumed ?? null,
    },
    traderAccountAfter: {
      readAtSlot: input.traderAfter.slot,
      lamports: input.traderAfter.lamports.toString(),
      dataLength: input.traderAfter.dataLength,
      header: traderHeaderToJson(input.traderAfter.header),
      problems: [...input.traderAfter.problems],
    },
    phoenixApi: {
      baseUrl: input.apiBaseUrl,
      buildRegisterIxsResponse: input.buildResponse,
      sendRegisterIxsResponse: input.sendResponse,
    },
  };
}

/** `docs/receipts/` at the repository root. */
export function receiptsDirectory(): string {
  return fileURLToPath(new URL("../../../docs/receipts/", import.meta.url));
}

export function receiptFileName(receipt: Receipt): string {
  return `g0-mainnet-${receipt.role}-${receipt.transaction.signature.slice(0, 16)}.json`;
}

/** Write the receipt; never overwrites an existing file. Returns the path written. */
export function writeReceipt(receipt: Receipt, directory: string = receiptsDirectory()): string {
  const path = join(directory, receiptFileName(receipt));
  try {
    mkdirSync(directory, { recursive: true });
    writeFileSync(path, `${JSON.stringify(receipt, null, 2)}\n`, { flag: "wx" });
  } catch (error: unknown) {
    throw new ReceiptError(`cannot write the receipt to ${path}`, { cause: error });
  }
  return path;
}
