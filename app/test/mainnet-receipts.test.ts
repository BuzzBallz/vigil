import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { recordedLaunch } from "../lib/launch-figures.ts";
import {
  amountOf,
  exactAmount,
  mainnetTransaction,
  readMainnetTransactions,
} from "../lib/mainnet-receipts.ts";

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
  });

  void it("lists the launch's borrow and first hedge, oldest first", async () => {
    const found = await readMainnetTransactions();
    const labels = found.map((entry) => entry.label);
    assert.ok(labels.includes("borrow"));
    assert.ok(labels.indexOf("rebalance hedge") > labels.indexOf("borrow"));
  });

  void it("reads what a step moved from its arguments, to the last digit", () => {
    assert.equal(exactAmount(12_000_000n, 6), "12");
    assert.equal(exactAmount(1_739_753n, 6), "1.739753");
    assert.equal(exactAmount(2_619_886n, 8), "0.02619886");
    assert.equal(exactAmount(1_234_500_000n, 6), "1,234.5");
    assert.equal(amountOf({ amountAtoms: "4000000" }), "4 USDC");
    assert.equal(amountOf({ amountRaw: "2619886", token: "TSLAx" }), "0.02619886 TSLAx");
  });

  void it("gives no amount when the arguments name none, or name a token it does not know", () => {
    assert.equal(amountOf(undefined), null);
    assert.equal(amountOf({}), null);
    assert.equal(amountOf({ shares: "12000000000" }), null);
    assert.equal(amountOf({ amountAtoms: "1e6" }), null);
    assert.equal(amountOf({ amountAtoms: 4_000_000 }), null);
    assert.equal(amountOf({ amountRaw: "5", token: "NOPE" }), null);
    assert.equal(amountOf({ amountRaw: "5" }), null);
  });

  void it("records the launch's first lend, deposit and borrow from the receipts", async () => {
    const recorded = recordedLaunch(await readMainnetTransactions());
    assert.deepEqual(recorded, {
      lent: "12 USDC",
      posted: "0.02619886 TSLAx",
      borrowed: "4 USDC",
    });
    assert.deepEqual(recordedLaunch([]), { lent: null, posted: null, borrowed: null });
  });
});
