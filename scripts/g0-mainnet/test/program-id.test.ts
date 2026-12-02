import { readFileSync } from "node:fs";

import { address, isAddress } from "@solana/kit";
import { describe, expect, it } from "vitest";

import { ProgramIdMismatchError } from "../src/errors.ts";
import {
  assertProgramIdMatchesRepository,
  assertProgramIdMatchesSource,
  parseDeclaredProgramId,
  programSourcePath,
} from "../src/program-id.ts";

const ID = "BG3xSXxQraXUFYqGxe7vLUonk4s211eGzEokcvuCvTyY";
const OTHER = "EtrnLzgbS7nMMy5fbD42kXiUzGg8XQzJ972Xtk1cjWih";

const source = (body: string): string =>
  `use anchor_lang::prelude::*;\n\n${body}\n\n#[program]\npub mod vigil {}\n`;

describe("parseDeclaredProgramId", () => {
  it("reads the declared id", () => {
    expect(parseDeclaredProgramId(source(`declare_id!("${ID}");`))).toBe(ID);
  });

  it("tolerates whitespace and line breaks", () => {
    expect(parseDeclaredProgramId(source(`declare_id! (\n    "${ID}"\n);`))).toBe(ID);
  });

  it("ignores a commented-out declaration", () => {
    expect(
      parseDeclaredProgramId(
        source(`// declare_id!("${OTHER}");\ndeclare_id!("${ID}"); // old: ${OTHER}`),
      ),
    ).toBe(ID);
  });

  it("fails loudly when there is none", () => {
    expect(() => parseDeclaredProgramId(source(""))).toThrow(ProgramIdMismatchError);
    expect(() => parseDeclaredProgramId(source(`// declare_id!("${ID}");`))).toThrow(
      /no declare_id/,
    );
  });

  it("fails loudly when there are two", () => {
    expect(() =>
      parseDeclaredProgramId(source(`declare_id!("${ID}");\ndeclare_id!("${OTHER}");`)),
    ).toThrow(/2 declare_id! invocations/);
  });
});

describe("assertProgramIdMatchesSource", () => {
  it("accepts the declared id", () => {
    expect(assertProgramIdMatchesSource(address(ID), source(`declare_id!("${ID}");`))).toBe(ID);
  });

  it("refuses any other id, naming both", () => {
    expect(() =>
      assertProgramIdMatchesSource(address(OTHER), source(`declare_id!("${ID}");`)),
    ).toThrow(new RegExp(`VIGIL_PROGRAM_ID is ${OTHER} but .* declares ${ID}`));
  });
});

describe("against the repository", () => {
  const declared = parseDeclaredProgramId(readFileSync(programSourcePath(), "utf8"));

  it("finds exactly one declare_id! in programs/vigil/src/lib.rs", () => {
    expect(isAddress(declared)).toBe(true);
  });

  it("accepts the repository's id and refuses another", () => {
    expect(assertProgramIdMatchesRepository(address(declared))).toBe(declared);
    expect(() => assertProgramIdMatchesRepository(address(OTHER))).toThrow(ProgramIdMismatchError);
  });

  it("fails loudly when the source cannot be read", () => {
    expect(() =>
      assertProgramIdMatchesRepository(address(declared), "/nonexistent/lib.rs"),
    ).toThrow(/cannot read the program source/);
  });
});
