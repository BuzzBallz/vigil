/**
 * Read access to `docs/contracts/fixtures/litesvm-flow.json`, the byte-exact
 * record of transactions that succeeded on LiteSVM against the program. The
 * unwind builders are pinned to it. Test-only; nothing here touches the network.
 */

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { address, isSignerRole, isWritableRole } from "@solana/kit";
import type { Address, Instruction } from "@solana/kit";

import { base64ToBytes, bytesToHex } from "../src/bytes.ts";
import { ACTIVE_TRADER_BUFFER, GLOBAL_TRADER_INDEX } from "../src/constants.ts";
import type { UnwindNetwork } from "../src/unwind/keys.ts";

interface FixtureAccount {
  readonly index: number;
  readonly kind: string;
  readonly name: string;
  readonly pubkey: string;
  readonly signer: boolean;
  readonly writable: boolean;
}

export interface FixtureInstruction {
  readonly accounts: readonly FixtureAccount[];
  readonly data_hex: string;
  readonly instruction: string;
  readonly program_id: string;
}

interface FixtureCall {
  readonly flow: string;
  readonly step: string;
  readonly instructions: readonly FixtureInstruction[];
  readonly return_data_base64: string | null;
  readonly args: Record<string, unknown>;
}

interface FixtureSnapshot {
  readonly flow: string;
  readonly step: string;
  readonly accounts: readonly {
    readonly name: string;
    readonly address: string;
    readonly data_base64: string;
    readonly owner: string;
  }[];
}

interface FlowFile {
  readonly program_id: string;
  readonly calls: readonly FixtureCall[];
  readonly snapshots: readonly FixtureSnapshot[];
}

const path = fileURLToPath(
  new URL("../../../docs/contracts/fixtures/litesvm-flow.json", import.meta.url),
);
export const flow = JSON.parse(readFileSync(path, "utf8")) as FlowFile;

export function call(flowName: string, stepPrefix: string): FixtureCall {
  const found = flow.calls.find(
    (candidate) => candidate.flow === flowName && candidate.step.startsWith(stepPrefix),
  );
  if (found === undefined) {
    throw new Error(`fixture: no call ${flowName} / ${stepPrefix}`);
  }
  return found;
}

export function instructionOf(fixtureCall: FixtureCall, name: string): FixtureInstruction {
  const found = fixtureCall.instructions.find((candidate) => candidate.instruction === name);
  if (found === undefined) {
    throw new Error(`fixture: no instruction ${name} in ${fixtureCall.step}`);
  }
  return found;
}

/** The address the fixture gives an account of one of its instructions. */
export function named(instruction: FixtureInstruction, name: string): Address {
  const found = instruction.accounts.find((account) => account.name === name);
  if (found === undefined) {
    throw new Error(`fixture: no account ${name} in ${instruction.instruction}`);
  }
  return address(found.pubkey);
}

export function snapshotAccount(flowName: string, step: string, name: string): Uint8Array {
  const snapshot = flow.snapshots.find((s) => s.flow === flowName && s.step === step);
  const account = snapshot?.accounts.find((a) => a.name === name);
  if (account === undefined) {
    throw new Error(`fixture: no snapshot account ${flowName} / ${step} / ${name}`);
  }
  return base64ToBytes(account.data_base64);
}

const unwindCall = call("unwind", "unwind:");
const repay = instructionOf(unwindCall, "repay");

/** The fixture's network: mainnet's fixed accounts, the fixture's USDC and Phoenix accounts. */
export const fixtureNetwork: UnwindNetwork = {
  programId: address(flow.program_id),
  usdcMint: named(repay, "cash.usdc_mint"),
  phusdMint: named(repay, "cash.phusd_mint"),
  phusdGlobalVault: named(repay, "cash.phoenix_global_vault"),
  perpAssetMap: named(repay, "cash.perp_asset_map"),
  withdrawQueue: named(repay, "cash.withdraw_queue"),
  globalTraderIndex: [GLOBAL_TRADER_INDEX],
  activeTraderBuffer: [ACTIVE_TRADER_BUFFER],
};

export const fixtureOwner: Address = named(repay, "owner");

/** An instruction in the fixture's shape, for `toEqual`. */
export function asFixture(instruction: Instruction): {
  program_id: string;
  accounts: { pubkey: string; signer: boolean; writable: boolean }[];
  data_hex: string;
} {
  return {
    program_id: instruction.programAddress,
    accounts: (instruction.accounts ?? []).map((meta) => ({
      pubkey: meta.address,
      signer: isSignerRole(meta.role),
      writable: isWritableRole(meta.role),
    })),
    data_hex: bytesToHex(Uint8Array.from(instruction.data ?? [])),
  };
}

export function fixtureShape(instruction: FixtureInstruction): ReturnType<typeof asFixture> {
  return {
    program_id: instruction.program_id,
    accounts: instruction.accounts.map((account) => ({
      pubkey: account.pubkey,
      signer: account.signer,
      writable: account.writable,
    })),
    data_hex: instruction.data_hex,
  };
}
