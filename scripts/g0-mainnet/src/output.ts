/**
 * Results go to stdout, one line at a time; logs go to stderr (`logger.ts`).
 * `console` is never used.
 */

import { capabilityNames, preferenceNames } from "./trader-header.ts";
import type { TraderHeader } from "./trader-header.ts";

export type Out = (line: string) => void;

/**
 * The commands end by setting `process.exitCode`, never by calling
 * `process.exit`, so a pending write to a pipe is always flushed.
 */
export const writeStdout: Out = (line) => {
  process.stdout.write(`${line}\n`);
};

/** `label : value` with the labels aligned. */
export function field(label: string, value: string, indent = 0): string {
  return `${" ".repeat(indent)}${label.padEnd(34 - indent)}: ${value}`;
}

/** The decoded header, one field per line. */
export function headerLines(header: TraderHeader, indent = 2): string[] {
  const flags = `0x${header.capabilityFlags.toString(16)} (${capabilityNames(header.capabilityFlags).join(", ") || "none"})`;
  const preferences = `${header.preferenceBits} (${preferenceNames(header.preferenceBits).join(", ") || "none"})`;
  const delegated =
    header.positionAuthority === header.authority
      ? `${header.positionAuthority} (same as the authority: no delegate)`
      : `${header.positionAuthority} (a delegate is set)`;
  return [
    field("authority", header.authority, indent),
    field("position authority", delegated, indent),
    field("capability flags", flags, indent),
    field("preference bits", preferences, indent),
    field("max positions", header.maxPositions.toString(), indent),
    field("header key", header.key, indent),
    field("pda / subaccount index", `${header.pdaIndex} / ${header.subaccountIndex}`, indent),
    field("collateral (quote lots)", header.quoteLotCollateral.toString(), indent),
    field("last deposit slot", header.lastDepositSlot.toString(), indent),
  ];
}
