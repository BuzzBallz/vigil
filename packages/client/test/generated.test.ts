import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import idl from "../../../docs/contracts/vigil.idl.json" with { type: "json" };
import { render } from "../scripts/render.ts";
import { LENDER_POSITION_DISCRIMINATOR } from "../src/accounts.ts";
import {
  ACCOUNT_DISCRIMINATORS,
  INSTRUCTION_DISCRIMINATORS,
  PROGRAM_ERRORS,
} from "../src/generated.ts";

const sighash = (preimage: string): Uint8Array =>
  Uint8Array.from(createHash("sha256").update(preimage).digest().subarray(0, 8));

describe("generated.ts", () => {
  it("is what the generator renders from the committed IDL", () => {
    const committed = readFileSync(new URL("../src/generated.ts", import.meta.url), "utf8");
    expect(committed).toBe(render(idl));
  });

  it("carries Anchor's discriminators", () => {
    for (const [name, discriminator] of Object.entries(ACCOUNT_DISCRIMINATORS)) {
      expect(discriminator, name).toEqual(sighash(`account:${name}`));
    }
    for (const [name, discriminator] of Object.entries(INSTRUCTION_DISCRIMINATORS)) {
      expect(discriminator, name).toEqual(sighash(`global:${name}`));
    }
  });

  it("covers every instruction and error of the IDL", () => {
    expect(Object.keys(INSTRUCTION_DISCRIMINATORS)).toHaveLength(idl.instructions.length);
    expect(Object.keys(PROGRAM_ERRORS)).toHaveLength(idl.errors.length);
    expect(PROGRAM_ERRORS[6082]).toBe("LenderPositionInvalid");
  });

  it("pins the LenderPosition discriminator, which the IDL does not carry", () => {
    expect(LENDER_POSITION_DISCRIMINATOR).toEqual(sighash("account:LenderPosition"));
    expect(Buffer.from(LENDER_POSITION_DISCRIMINATOR).toString("hex")).toBe("a562f4ccd19e5813");
  });
});
