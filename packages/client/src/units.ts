const U64_MAX = 2n ** 64n - 1n;

/** `"12.5"` with `decimals` places as raw units, or null when it is not a plain amount that fits a u64. */
export function parseTokenAmount(text: string, decimals: number): bigint | null {
  const match = /^(\d+)(?:\.(\d+))?$/.exec(text.trim());
  const fraction = match?.[2] ?? "";
  if (match?.[1] === undefined || fraction.length > decimals) {
    return null;
  }
  const raw =
    BigInt(match[1]) * 10n ** BigInt(decimals) + BigInt(fraction.padEnd(decimals, "0") || "0");
  return raw <= U64_MAX ? raw : null;
}

/** `"12.5"` as USDC atoms (six decimals). */
export const parseUsdc = (text: string): bigint | null => parseTokenAmount(text, 6);
