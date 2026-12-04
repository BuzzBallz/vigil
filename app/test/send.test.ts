import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { isPending } from "../lib/send.ts";

void describe("a sent transaction", () => {
  void it("stays pending until it lands, fails or outlives its blockhash", () => {
    assert.equal(isPending(null, 1_000), true);
    assert.equal(isPending(null, 200_000), false);
    assert.equal(isPending({ err: null, confirmationStatus: "processed" }, 1_000), true);
    assert.equal(isPending({ err: null, confirmationStatus: "confirmed" }, 1_000), false);
    assert.equal(isPending({ err: "failed", confirmationStatus: "processed" }, 1_000), false);
  });
});
