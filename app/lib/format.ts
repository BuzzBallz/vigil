/** Micro-units (USDC atoms) as a decimal string with six decimals, without floating point. */
export function formatUsdc(atoms: bigint): string {
  const whole = atoms / 1_000_000n;
  const fraction = (atoms % 1_000_000n).toString().padStart(6, "0");
  return `${whole.toString()}.${fraction}`;
}

export function shortAddress(address: string): string {
  return `${address.slice(0, 4)}…${address.slice(-4)}`;
}
