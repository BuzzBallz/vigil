/**
 * `VIGIL_PROGRAM_ID` must be the `declare_id!` of the program source.
 *
 * The two trader accounts are derived from PDAs of that program id. Accounts
 * registered for any other id could never be signed for by the program that
 * is deployed, and their rent would be lost.
 */

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import type { Address } from "@solana/kit";

import { ProgramIdMismatchError } from "./errors.ts";

/** `programs/vigil/src/lib.rs`, relative to this file. */
export function programSourcePath(): string {
  return fileURLToPath(new URL("../../../programs/vigil/src/lib.rs", import.meta.url));
}

const DECLARE_ID = /declare_id!\s*\(\s*"([1-9A-HJ-NP-Za-km-z]{32,44})"\s*\)/g;

/** Remove `//` line comments, so a commented-out `declare_id!` is not read. */
function stripLineComments(source: string): string {
  return source
    .split("\n")
    .map((line) => {
      const index = line.indexOf("//");
      return index === -1 ? line : line.slice(0, index);
    })
    .join("\n");
}

/** The single `declare_id!("...")` of a Rust source text. */
export function parseDeclaredProgramId(source: string): string {
  const matches = [...stripLineComments(source).matchAll(DECLARE_ID)];
  const [first, ...others] = matches;
  if (first === undefined) {
    throw new ProgramIdMismatchError('no declare_id!("...") found in the program source');
  }
  if (others.length > 0) {
    throw new ProgramIdMismatchError(
      `${matches.length} declare_id! invocations found in the program source; expected exactly one`,
    );
  }
  const id = first[1];
  if (id === undefined) {
    throw new ProgramIdMismatchError("declare_id! matched without a program id");
  }
  return id;
}

/** Throw unless `programId` is the id declared in `source`. Returns the declared id. */
export function assertProgramIdMatchesSource(programId: Address, source: string): string {
  const declared = parseDeclaredProgramId(source);
  if (declared !== programId) {
    throw new ProgramIdMismatchError(
      `VIGIL_PROGRAM_ID is ${programId} but programs/vigil/src/lib.rs declares ${declared}. ` +
        "Trader accounts registered for a program id other than the deployed one are useless: " +
        "fix .env or declare_id! (and rebuild) before going further.",
    );
  }
  return declared;
}

/** Read `programs/vigil/src/lib.rs` and check `programId` against it. */
export function assertProgramIdMatchesRepository(
  programId: Address,
  path: string = programSourcePath(),
): string {
  let source: string;
  try {
    source = readFileSync(path, "utf8");
  } catch (error: unknown) {
    throw new ProgramIdMismatchError(`cannot read the program source at ${path}`, { cause: error });
  }
  return assertProgramIdMatchesSource(programId, source);
}
