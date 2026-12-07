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

  void it("names a receipt the operator tool did not write from its schema", () => {
    const transaction = { signature: "sig", slot: 1, error: null };
    assert.equal(
      mainnetTransaction("a.json", { schema: "vigil.unwind-receipt/1", transaction })?.label,
      "sell to repay",
    );
    assert.equal(
      mainnetTransaction("a.json", { schema: "vigil.swap-receipt/1", transaction }),
      null,
    );
  });

  void it("reads a slot written as a decimal string, as the liquidator bot writes it", () => {
    const receipt = (slot: unknown): Parameters<typeof mainnetTransaction>[1] => ({
      schema: "vigil.liquidator-receipt/1",
      transaction: { signature: "sig", slot, error: null },
    });
    assert.equal(mainnetTransaction("a.json", receipt("478623164"))?.slot, 478623164);
    assert.equal(mainnetTransaction("a.json", receipt("12e3")), null);
    assert.equal(mainnetTransaction("a.json", receipt(1.5)), null);
  });

  void it("lists the deploy, the liquidation and the sell to repay in their place", async () => {
    const labels = (await readMainnetTransactions()).map((entry) => entry.label);
    assert.equal(labels[0], "deploy");
    assert.ok(labels.indexOf("liquidate (bot)") > labels.lastIndexOf("rebalance hedge"));
    assert.ok(labels.indexOf("sell to repay") > labels.indexOf("liquidate (bot)"));
    assert.ok(labels.indexOf("repay") > labels.indexOf("sell to repay"));
    assert.equal(labels.length, 27);
  });

  void it("lists the launch's borrow and first hedge, oldest first", async () => {
    const found = await readMainnetTransactions();
    const labels = found.map((entry) => entry.label);
    assert.ok(labels.includes("borrow"));
    assert.ok(labels.indexOf("rebalance hedge") > labels.indexOf("borrow"));
  });
});
