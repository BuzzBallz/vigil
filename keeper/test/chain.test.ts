import { afterEach, describe, expect, it, vi } from "vitest";

import { connect } from "../src/chain.ts";

describe("the keeper's clock", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("is the unix timestamp of the Clock sysvar", async () => {
    const data = Buffer.alloc(40);
    data.writeBigInt64LE(1_796_423_475n, 32);
    const methods: string[] = [];
    vi.stubGlobal("fetch", (_url: string, init: { body: string }) => {
      const { id, method } = JSON.parse(init.body) as { id: string; method: string };
      methods.push(method);
      const value = {
        data: [data.toString("base64"), "base64"],
        executable: false,
        lamports: 1,
        owner: "Sysvar1111111111111111111111111111111111111",
        space: 40,
      };
      return Promise.resolve(
        new Response(
          JSON.stringify({ jsonrpc: "2.0", id, result: { context: { slot: 1 }, value } }),
        ),
      );
    });
    const chain = connect("http://rpc.invalid", "11111111111111111111111111111111", null);
    await expect(chain.nowS()).resolves.toBe(1_796_423_475);
    expect(methods).toEqual(["getAccountInfo"]);
  });
});
