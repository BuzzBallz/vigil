/** `"12.5"` as USDC atoms (six decimals), or null when it is not a plain decimal amount. */
export function parseUsdc(text: string): bigint | null {
  const match = /^(\d+)(?:\.(\d{1,6}))?$/.exec(text.trim());
  if (match?.[1] === undefined) {
    return null;
  }
  return BigInt(match[1]) * 1_000_000n + BigInt((match[2] ?? "").padEnd(6, "0"));
}
