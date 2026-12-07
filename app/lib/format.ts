/** Micro-units (USDC atoms) as a decimal string with six decimals, without floating point. */
export function formatUsdc(atoms: bigint): string {
  const whole = atoms / 1_000_000n;
  const fraction = (atoms % 1_000_000n).toString().padStart(6, "0");
  return `${whole.toString()}.${fraction}`;
}

/** A raw token amount in whole tokens, four decimals, without floating point. */
export function formatTokens(raw: bigint, decimals: number): string {
  const unit = 10n ** BigInt(decimals);
  const fraction = ((raw % unit) * 10_000n) / unit;
  return `${(raw / unit).toLocaleString("en-US")}.${fraction.toString().padStart(4, "0")}`;
}

export function shortAddress(address: string): string {
  return `${address.slice(0, 4)}…${address.slice(-4)}`;
}

/** Micro-USD as dollars and cents, rounded towards zero: for headline figures. */
export function formatUsd(micro: bigint): string {
  const absolute = micro < 0n ? -micro : micro;
  const cents = (absolute / 10_000n) % 100n;
  const dollars = (absolute / 1_000_000n).toLocaleString("en-US");
  return `${micro < 0n ? "-" : ""}$${dollars}.${cents.toString().padStart(2, "0")}`;
}

/** Like `formatUsd`, but a million or more is abbreviated: $1.25M. The exact figure stays in `formatUsd`. */
export function formatUsdShort(micro: bigint): string {
  const absolute = micro < 0n ? -micro : micro;
  const steps = [
    [1_000_000_000_000_000n, "B"],
    [1_000_000_000_000n, "M"],
  ] as const;
  const step = steps.find(([unit]) => absolute >= unit);
  if (step === undefined) return formatUsd(micro);
  const [unit, suffix] = step;
  const hundredths = (absolute * 100n) / unit;
  const whole = (hundredths / 100n).toString();
  const fraction = (hundredths % 100n).toString().padStart(2, "0").replace(/0+$/, "");
  return `${micro < 0n ? "-" : ""}$${whole}${fraction === "" ? "" : `.${fraction}`}${suffix}`;
}

export const formatBps = (bps: number): string => `${(bps / 100).toFixed(2)}%`;

const NEW_YORK = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  weekday: "short",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

export const formatNewYork = (ts: number): string => `${NEW_YORK.format(ts * 1000)} ET`;

/** `1d 04:05:09`, never negative. */
export function formatCountdown(seconds: number): string {
  const left = Math.max(0, Math.floor(seconds));
  const days = Math.floor(left / 86_400);
  const clock = [Math.floor(left / 3600) % 24, Math.floor(left / 60) % 60, left % 60]
    .map((part) => String(part).padStart(2, "0"))
    .join(":");
  return days === 0 ? clock : `${String(days)}d ${clock}`;
}

/**
 * Micro-USD with nothing rounded away below ten dollars (up to six decimals, at least two), and
 * as `formatUsd` from there: a debt of 0.400001 or a position worth 37 cents stays readable.
 */
export function formatUsdExact(micro: bigint): string {
  const absolute = micro < 0n ? -micro : micro;
  if (absolute >= 10_000_000n) return formatUsd(micro);
  const fraction = (absolute % 1_000_000n)
    .toString()
    .padStart(6, "0")
    .replace(/0{1,4}$/, "");
  return `${micro < 0n ? "-" : ""}$${(absolute / 1_000_000n).toString()}.${fraction}`;
}

/** A profit or a loss: `formatUsdExact` with its sign written, zero without one. */
export const formatUsdSigned = (micro: bigint): string =>
  `${micro > 0n ? "+" : ""}${formatUsdExact(micro)}`;

/** Basis points as a signed percentage, two decimals: `+1.38%`. */
export const formatPercentSigned = (bps: number): string =>
  `${bps > 0 ? "+" : ""}${(bps / 100).toFixed(2)}%`;

/** A signature is 88 characters: its two ends. */
export function shortSignature(signature: string): string {
  return signature.length <= 16 ? signature : `${signature.slice(0, 6)}…${signature.slice(-6)}`;
}

/** `HH:MM:SS` in the reader's time zone. */
export function formatTimeOfDay(ms: number): string {
  const date = new Date(ms);
  return [date.getHours(), date.getMinutes(), date.getSeconds()]
    .map((part) => String(part).padStart(2, "0"))
    .join(":");
}
