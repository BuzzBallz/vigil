/** `view_health` (docs/contracts/program-interface.md): read-only, meant to be simulated. */

import { AccountRole, address } from "@solana/kit";
import type { Address, Instruction, ReadonlyUint8Array } from "@solana/kit";

import {
  PHOENIX_GLOBAL_CONFIG,
  PHOENIX_PROGRAM_ID,
} from "../../../scripts/g0-mainnet/src/constants.ts";
import { HAWKEYE_PROGRAM_ID } from "./cash.ts";
import { INSTRUCTION_DISCRIMINATORS, PROGRAM_ID } from "./generated.ts";
import type { TraderLists, ViewCollateralAccounts } from "./instructions.ts";
import { Reader } from "./reader.ts";
import type { Session } from "./view-collateral.ts";

const HEADER_LEN = 64;
const POSITION_LEN = 120;
const LAYOUT_VERSION = 1;
const NO_SESSION = 255;
/** The order of the program's session codes. */
const SESSIONS: readonly Session[] = ["OPEN", "EXTENDED", "NIGHT", "WEEKEND"];

export const HEALTH_FLAGS = { NOT_LINKED: 1 << 13, SESSION_OVERRIDE: 1 << 14 } as const;

/** Compute units to request (docs/contracts/program-interface.md, "Compute units"). */
export function viewHealthUnits(positionCount: number): number {
  if (positionCount <= 1) return 200_000;
  return positionCount <= 4 ? 300_000 : 450_000;
}

export interface ViewHealthAccounts {
  readonly pool: Address;
  readonly marginAccount: Address;
  readonly perpAssetMap: Address;
  readonly calendar: Address;
  readonly hedgeTrader: Address;
  readonly positions: ViewCollateralAccounts["positions"];
  /** Phoenix's trader lists once the account is linked, null before. */
  readonly lists: TraderLists | null;
}

/** `override` null prices the account now; a session prices it as if that session were in force. */
export function viewHealthInstruction(
  accounts: ViewHealthAccounts,
  override: Session | null,
): Instruction {
  const args = override === null ? [0] : [1, SESSIONS.indexOf(override)];
  const { lists } = accounts;
  return {
    programAddress: address(PROGRAM_ID),
    accounts: [
      accounts.pool,
      accounts.marginAccount,
      accounts.perpAssetMap,
      PHOENIX_GLOBAL_CONFIG,
      PHOENIX_PROGRAM_ID,
      accounts.calendar,
      accounts.hedgeTrader,
      HAWKEYE_PROGRAM_ID,
      ...accounts.positions.flatMap((position) => [position.asset, position.mint]),
      ...(lists ? [...lists.globalTraderIndex, ...lists.activeTraderBuffer] : []),
    ].map((key) => ({ address: key, role: AccountRole.READONLY })),
    data: Uint8Array.of(...INSTRUCTION_DISCRIMINATORS.view_health, ...args),
  };
}

export interface HealthView {
  readonly flags: number;
  /** null: the calendar does not cover the Clock's instant. */
  readonly session: Session | null;
  readonly nextSession: Session | null;
  readonly linked: boolean;
  /** `creditMaint + equity >= debt`: below it, the account is de-risked. */
  readonly healthy: boolean;
  readonly unixTimestamp: bigint;
  readonly slot: bigint;
  /** Micro-USD. `buyingPower` is the initial excess `creditInit + equity - debt`; negative: no new risk. */
  readonly creditInit: bigint;
  readonly creditMaint: bigint;
  readonly equity: bigint;
  readonly debt: bigint;
  readonly buyingPower: bigint;
  readonly positions: readonly {
    readonly mint: Address;
    readonly amountRaw: bigint;
    readonly value: bigint;
    readonly creditInit: bigint;
    readonly hedged: bigint;
    readonly flags: number;
  }[];
}

function session(code: number): Session | null {
  if (code === NO_SESSION) return null;
  const name = SESSIONS[code];
  if (name === undefined) {
    throw new RangeError(`view_health: unknown session code ${String(code)}`);
  }
  return name;
}

export function decodeViewHealth(data: ReadonlyUint8Array): HealthView {
  const r = new Reader(data);
  const version = r.u8();
  const count = r.u8();
  if (version !== LAYOUT_VERSION || data.length !== HEADER_LEN + POSITION_LEN * count) {
    throw new RangeError(
      `view_health: version ${String(version)}, ${String(data.length)} bytes for ${String(count)} positions`,
    );
  }
  const flags = r.u16();
  const now = session(r.u8());
  const nextSession = session(r.u8());
  r.u8();
  const status = r.u8();
  const header = {
    flags,
    session: now,
    nextSession,
    linked: (status & 4) !== 0,
    healthy: (status & 2) !== 0,
    unixTimestamp: r.i64(),
    slot: r.u64(),
    creditInit: r.u64(),
    creditMaint: r.u64(),
    equity: r.i64(),
    debt: r.u64(),
    buyingPower: r.i64(),
  };
  const positions = Array.from({ length: count }, () => {
    const mint = r.pubkey();
    const amountRaw = r.u64();
    r.bytes(24); // multiplier, price_init, price_maint
    r.u64(); // value_init
    const value = r.u64();
    const creditInit = r.u64();
    r.u64(); // credit_maint
    const hedged = r.u64();
    r.u64(); // hedged_maint
    const positionFlags = r.u16();
    r.bytes(6);
    return { mint, amountRaw, value, creditInit, hedged, flags: positionFlags };
  });
  return { ...header, positions };
}
