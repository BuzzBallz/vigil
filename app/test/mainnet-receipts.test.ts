import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { mainnetTransaction, readMainnetTransactions } from "../lib/mainnet-receipts.ts";

void describe("mainnet receipts", () => {
  void it("keeps confirmed transactions only", () => {
    const transaction = { signature: "sig", slot: 1, error: null };
    assert.equal(
      mainnetTransaction("a.json", { command: "set-weights", transaction })?.label,
      "set weights",
    );
    assert.equal(
      mainnetTransaction("a.json", {
        command: "borrow",
        transaction: { ...transaction, error: "x" },
      }),
      null,
    );
    assert.equal(mainnetTransaction("a.json", { transaction }), null);
  });

  void it("lists the launch's borrow and first hedge, oldest first", async () => {
    const found = await readMainnetTransactions();
    const labels = found.map((entry) => entry.label);
    assert.ok(labels.includes("borrow"));
    assert.ok(labels.indexOf("rebalance hedge") > labels.indexOf("borrow"));
  });
});
