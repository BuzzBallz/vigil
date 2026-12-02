/**
 * What a trader account address holds on chain, and whether it is the account
 * `link_phoenix` will accept.
 *
 * `RegisterTrader` is permissionless: anyone can create the trader account of
 * one of our PDAs with parameters of their choosing, and anyone can send
 * lamports to its address. Nothing found at the address is trusted; it is
 * checked field by field, with the same rules as `validate_trader_header` in
 * `programs/vigil/src/phoenix.rs`.
 */

import type { Address } from "@solana/kit";

import {
  MAX_ACCEPTED_MAX_POSITIONS,
  MAX_POSITIONS,
  MIN_ACCEPTED_MAX_POSITIONS,
  PHOENIX_PROGRAM_ID,
  TRADER_PDA_INDEX,
  TRADER_SUBACCOUNT_INDEX,
} from "./constants.ts";
import { describeError } from "./errors.ts";
import type { AccountInfo } from "./rpc.ts";
import {
  capabilityNames,
  decodeTraderHeader,
  hasCapabilities,
  isDelegated,
  positionAuthoritySwapDisabled,
  REQUIRED_CAPABILITIES,
} from "./trader-header.ts";
import type { TraderHeader } from "./trader-header.ts";

export interface ExpectedTrader {
  /** The address we derived: `["trader", authority, [0, 0]]` under Phoenix. */
  readonly address: Address;
  /** Our PDA. */
  readonly authority: Address;
}

export type TraderAccountState =
  /** Nothing at the address: the normal state before registration. */
  | { readonly kind: "absent" }
  /** Something is at the address, but Phoenix does not own it (e.g. lamports sent by a stranger). */
  | {
      readonly kind: "not-phoenix";
      readonly owner: Address;
      readonly lamports: bigint;
      readonly dataLength: number;
    }
  /** Owned by Phoenix, but the data is not a trader header. */
  | {
      readonly kind: "undecodable";
      readonly lamports: bigint;
      readonly dataLength: number;
      readonly reason: string;
    }
  /** A Phoenix trader account. `problems` is empty when `link_phoenix` would accept it. */
  | {
      readonly kind: "registered";
      readonly header: TraderHeader;
      readonly lamports: bigint;
      readonly dataLength: number;
      readonly activated: boolean;
      readonly problems: readonly string[];
    };

/** The rules of `validate_trader_header`, as a list of what is wrong. */
export function linkProblems(header: TraderHeader, expected: ExpectedTrader): string[] {
  const problems: string[] = [];
  if (header.key !== expected.address) {
    problems.push(`header key is ${header.key}, not the account address ${expected.address}`);
  }
  if (header.authority !== expected.authority) {
    problems.push(`authority is ${header.authority}, expected our PDA ${expected.authority}`);
  }
  if (header.pdaIndex !== TRADER_PDA_INDEX || header.subaccountIndex !== TRADER_SUBACCOUNT_INDEX) {
    problems.push(
      `not the cross account: pda_index ${header.pdaIndex}, subaccount_index ${header.subaccountIndex}`,
    );
  }
  if (!hasCapabilities(header, REQUIRED_CAPABILITIES)) {
    const missing = capabilityNames(REQUIRED_CAPABILITIES & ~header.capabilityFlags);
    problems.push(
      `not activated: capability flags 0x${header.capabilityFlags.toString(16)} lack ${missing.join(", ")}`,
    );
  }
  if (
    header.maxPositions < MIN_ACCEPTED_MAX_POSITIONS ||
    header.maxPositions > MAX_ACCEPTED_MAX_POSITIONS
  ) {
    problems.push(
      `max_positions is ${header.maxPositions}, outside ${MIN_ACCEPTED_MAX_POSITIONS}..${MAX_ACCEPTED_MAX_POSITIONS}`,
    );
  }
  if (!positionAuthoritySwapDisabled(header)) {
    problems.push(
      "preference bit 1 (disable-position-authority-swap) is clear: a delegate could swap collateral",
    );
  }
  return problems;
}

/**
 * What a registration made by this tool must additionally look like: exactly
 * the parameters we asked for, no delegate, no collateral.
 */
export function freshRegistrationProblems(
  header: TraderHeader,
  expected: ExpectedTrader,
): string[] {
  const problems = linkProblems(header, expected);
  if (header.maxPositions !== MAX_POSITIONS) {
    problems.push(`max_positions is ${header.maxPositions}, we registered ${MAX_POSITIONS}`);
  }
  if (isDelegated(header)) {
    problems.push(`a position authority is already set: ${header.positionAuthority}`);
  }
  if (header.quoteLotCollateral !== 0n) {
    problems.push(`collateral is ${header.quoteLotCollateral.toString()} quote lots, expected 0`);
  }
  return problems;
}

/** Classify what an RPC read returned for a trader account address. */
export function inspectTraderAccount(
  account: AccountInfo | null,
  expected: ExpectedTrader,
): TraderAccountState {
  if (account === null) {
    return { kind: "absent" };
  }
  if (account.owner !== PHOENIX_PROGRAM_ID) {
    return {
      kind: "not-phoenix",
      owner: account.owner,
      lamports: account.lamports,
      dataLength: account.data.length,
    };
  }
  let header: TraderHeader;
  try {
    header = decodeTraderHeader(account.data);
  } catch (error: unknown) {
    return {
      kind: "undecodable",
      lamports: account.lamports,
      dataLength: account.data.length,
      reason: describeError(error),
    };
  }
  return {
    kind: "registered",
    header,
    lamports: account.lamports,
    dataLength: account.data.length,
    activated: hasCapabilities(header, REQUIRED_CAPABILITIES),
    problems: linkProblems(header, expected),
  };
}
