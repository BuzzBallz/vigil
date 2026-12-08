/**
 * Amounts as people type them: a comma is read as the decimal separator ("0,005" is 0.005), as a
 * French keyboard writes it. A field that holds both a comma and a point ("1,000.5") is refused,
 * because which one is the decimal separator cannot be told. No I/O.
 */

import { parseTokenAmount } from "@vigil/client";

export const MIXED_SEPARATORS =
  "Use a comma or a point for the decimals, not both: there are no thousands separators.";

/** The text with a decimal point. Null: it mixes a comma and a point. */
export function decimalText(text: string): string | null {
  const trimmed = text.trim();
  if (trimmed.includes(",") && trimmed.includes(".")) return null;
  return trimmed.replaceAll(",", ".");
}

/** Raw units of an amount with `decimals` decimals. Null: not such an amount. */
export function readAmount(text: string, decimals: number): bigint | null {
  const plain = decimalText(text);
  return plain === null ? null : parseTokenAmount(plain, decimals);
}

/** Why a typed amount cannot be read, in the fields' words. Null: it can, or nothing is typed. */
export function amountProblem(text: string, unit: string, decimals: number): string | null {
  if (text.trim() === "") return null;
  if (decimalText(text) === null) return MIXED_SEPARATORS;
  return readAmount(text, decimals) === null
    ? `An amount in ${unit} has at most ${String(decimals)} decimals.`
    : null;
}
