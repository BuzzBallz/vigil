/** Command-line parsing shared by `unwind` and `lut`: integers, addresses, caps. */

import { existsSync } from "node:fs";

import { isAddress } from "@solana/kit";
import type { Address } from "@solana/kit";

import { expandHome } from "../env.ts";
import { ConfigError } from "../errors.ts";

export function parseAddressOption(name: string, value: string | undefined): Address {
  if (value === undefined || !isAddress(value)) {
    throw new ConfigError(`--${name} must be a base58 Solana address`);
  }
  return value;
}

/** A non-negative integer no larger than `max`. */
export function parseIntegerOption(name: string, value: string, max: bigint): bigint {
  if (!/^\d{1,20}$/.test(value)) {
    throw new ConfigError(`--${name} must be a non-negative integer, not ${value}`);
  }
  const parsed = BigInt(value);
  if (parsed > max) {
    throw new ConfigError(
      `--${name} is ${value}; the most this command accepts is ${max.toString()}`,
    );
  }
  return parsed;
}

/**
 * The keypair path of `--send`: required, absolute (or ~/), existing. It is
 * not read here: the file is opened only after the last simulation.
 */
export function parseKeypairPath(send: boolean, value: string | undefined): string | null {
  if (!send) {
    if (value !== undefined) {
      throw new ConfigError("--keypair is only read with --send");
    }
    return null;
  }
  if (value === undefined) {
    throw new ConfigError("--send needs --keypair <path to the owner's keypair file>");
  }
  const path = expandHome(value);
  if (!path.startsWith("/")) {
    throw new ConfigError("--keypair must be an absolute path, or start with ~/");
  }
  if (!existsSync(path)) {
    throw new ConfigError("--keypair does not point to an existing file");
  }
  return path;
}
